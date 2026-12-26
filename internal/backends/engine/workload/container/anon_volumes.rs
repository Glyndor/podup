//! Keeping the anonymous volumes of the container a recreate replaces.
//!
//! A container that declares a volume without a source (`volumes: [/data]`)
//! gets an anonymous volume: one the runtime names, that the compose file
//! never mentions and that no `volumes:` entry can point at. The image's own
//! `VOLUME` directives produce the same thing at their own paths.
//!
//! Recreating the container used to drop them: the replacement's spec went
//! out with an empty name, the runtime minted a fresh volume, and the data
//! the previous container had written stayed behind in a volume nothing
//! pointed at any more. `-V/--renew-anon-volumes` is the way out of that, so
//! it is the only thing that may throw the old volume away; without it the
//! replacement inherits the volume its predecessor had.
//!
//! The inheritance is by destination, the same rule docker compose v2 uses
//! (`buildContainerMountOptions`): the volume mounted at `/data` is the one
//! the replacement gets at `/data`. A volume the compose file names is not
//! inherited — the file's own name wins — and a mount the compose file
//! dropped is not brought back.

use std::collections::{HashMap, HashSet};

use crate::error::{ComposeError, Result};
use crate::libpod::types::container::{Mount, NamedVolume};
use crate::libpod::urlencoded;
use crate::libpod::API_PREFIX;

use crate::engine::{Engine, PodHandover};

impl Engine {
	/// Give the container that is about to replace `container_name` the
	/// anonymous volumes that container has.
	///
	/// `named_volumes` is the replacement's own volume list and is completed
	/// in place: an entry the compose file declared without a source takes
	/// the name of the volume its predecessor had at the same destination,
	/// and a path the image declares a `VOLUME` directive for gets the
	/// predecessor's volume added as an entry of its own.
	///
	/// `mounts` is the replacement's bind/tmpfs list, read to know which
	/// destinations already carry something else.
	pub(super) async fn inherit_anonymous_volumes(
		&self,
		member: &str,
		predecessor: &str,
		image: &str,
		named_volumes: &mut Vec<NamedVolume>,
		mounts: &[Mount],
	) -> Result<()> {
		// A pod replacement removes the predecessor before this runs, so its
		// volumes were read beforehand and handed over under the member's name,
		// whichever container the replacement is copied from.
		let handed_over = self
			.pod_handover
			.lock()
			.unwrap_or_else(std::sync::PoisonError::into_inner)
			.get(member)
			.map(|(_, volumes)| volumes.clone());
		let old = match handed_over {
			Some(volumes) => volumes,
			None => self.container_volumes(predecessor).await?,
		};
		if old.is_empty() {
			return Ok(());
		}
		// The volumes the compose file declares without a source: the same
		// destination gets the same volume.
		for nv in named_volumes.iter_mut() {
			if nv.name.is_empty() {
				if let Some(volume) = old.get(&nv.dest) {
					nv.name = volume.name.clone();
				}
			}
		}
		// The volumes the image declares with a `VOLUME` directive. The
		// runtime mounts an anonymous volume at each of those paths unless
		// the spec covers the destination, so the predecessor's volume is
		// inherited the same way. A path the compose file mounts itself is
		// already covered and is left alone.
		let covered: HashSet<String> = named_volumes
			.iter()
			.map(|nv| nv.dest.clone())
			.chain(mounts.iter().map(|m| m.destination.clone()))
			.collect();
		let uncovered: Vec<_> = old
			.iter()
			.filter(|(destination, _)| !covered.contains(*destination))
			.collect();
		if uncovered.is_empty() {
			return Ok(());
		}
		let image_volumes = self.image_volume_directives(image).await?;
		for (destination, volume) in uncovered {
			if !image_volumes.contains(destination) {
				continue;
			}
			named_volumes.push(NamedVolume {
				name: volume.name.clone(),
				dest: destination.clone(),
				options: if volume.rw {
					Vec::new()
				} else {
					vec!["ro".to_string()]
				},
				sub_path: None,
			});
		}
		Ok(())
	}

	/// The volume mounts an existing container has, keyed by the
	/// in-container path they are attached to.
	///
	/// A container that does not exist has nothing to inherit, so the
	/// "no such container" answer is an empty map and not an error.
	pub(in crate::backends::engine) async fn container_volumes(
		&self,
		container_name: &str,
	) -> Result<HashMap<String, crate::libpod::types::container::ContainerMount>> {
		let path = format!(
			"{API_PREFIX}/containers/{}/json",
			urlencoded(container_name)
		);
		match self
			.client
			.get_json::<crate::libpod::types::container::ContainerInspect>(&path)
			.await
		{
			Ok(inspect) => Ok(inspect.volumes_by_destination()),
			Err(e) if e.is_status(404) => Ok(HashMap::new()),
			Err(e) => Err(ComposeError::Podman(e)),
		}
	}

	/// Forget the volumes handed to `container_name` once its replacement exists,
	/// and refresh what an interrupt says.
	pub(crate) fn settle_pod_handover(&self, container_name: &str) {
		// The notice is written while the map is locked, so two settlements that
		// race each leave the text of the map as it is after both of them.
		let mut pending = self
			.pod_handover
			.lock()
			.unwrap_or_else(std::sync::PoisonError::into_inner);
		pending.remove(container_name);
		crate::ui::progress::set_exit_notice(pending_notice_of(&pending));
	}

	/// Drop the volumes handed over to containers that still exist. A run that
	/// stopped before it removed the pod left those attached, so nothing needs
	/// to be found. An entry is settled only when the container at its name has
	/// every handed-over volume attached at its path; a container that lacks one
	/// keeps the entry, so the interrupt notice still names that volume.
	pub(crate) async fn prune_pod_handover(&self) {
		let entries: Vec<_> = self
			.pod_handover
			.lock()
			.unwrap_or_else(std::sync::PoisonError::into_inner)
			.iter()
			.map(|(name, (_, volumes))| (name.clone(), volumes.clone()))
			.collect();
		for (name, handed) in entries {
			if let Ok(attached) = self.container_volumes(&name).await {
				let settled = handed.iter().all(|(destination, mount)| {
					attached
						.get(destination)
						.is_some_and(|live| live.name == mount.name)
				});
				if settled {
					self.settle_read_pod_handover(&name, &handed);
				}
			}
		}
	}

	/// Forget the handover of `container_name` only when the entry in the map is
	/// still the one that was read, with the same volume at each destination. An
	/// entry written while the volumes were being read belongs to a removal that
	/// has not been attached yet, so it is kept, and the notice keeps naming it.
	fn settle_read_pod_handover(
		&self,
		container_name: &str,
		read: &HashMap<String, crate::libpod::types::container::ContainerMount>,
	) {
		let mut pending = self
			.pod_handover
			.lock()
			.unwrap_or_else(std::sync::PoisonError::into_inner);
		let unchanged = pending.get(container_name).is_some_and(|(_, volumes)| {
			volumes.len() == read.len()
				&& volumes.iter().all(|(destination, mount)| {
					read.get(destination).is_some_and(|r| r.name == mount.name)
				})
		});
		if unchanged {
			pending.remove(container_name);
			crate::ui::progress::set_exit_notice(pending_notice_of(&pending));
		}
	}

	/// Make an interrupt say which anonymous volumes still hold data that no
	/// replacement has attached yet, or nothing when there are none.
	pub(crate) fn announce_pod_handover(&self) {
		let pending = self
			.pod_handover
			.lock()
			.unwrap_or_else(std::sync::PoisonError::into_inner);
		crate::ui::progress::set_exit_notice(pending_notice_of(&pending));
	}

	/// The text naming every volume a pod replacement left without a container,
	/// with the service, the path in the container and the volume's name, and how
	/// to look at its data. `None` when every volume has been attached.
	pub(crate) fn pending_volumes_notice(&self) -> Option<String> {
		let pending = self
			.pod_handover
			.lock()
			.unwrap_or_else(std::sync::PoisonError::into_inner);
		pending_notice_of(&pending)
	}

	/// The paths the image declares a `VOLUME` directive for.
	///
	/// An image that is not there has no volume directives, so the "no such
	/// image" answer is an empty set and not an error; any other failure is
	/// the caller's to hear about.
	async fn image_volume_directives(&self, image: &str) -> Result<HashSet<String>> {
		let path = format!("{API_PREFIX}/images/{}/json", urlencoded(image));
		match self
			.client
			.get_json::<crate::libpod::types::image::ImageInspect>(&path)
			.await
		{
			Ok(inspect) => Ok(inspect
				.config
				.and_then(|config| config.volumes)
				.map(|volumes| volumes.into_keys().collect())
				.unwrap_or_default()),
			Err(e) if e.is_status(404) => Ok(HashSet::new()),
			Err(e) => Err(ComposeError::Podman(e)),
		}
	}
}

/// The text of the notice for the volumes in `pending`, or `None` when there are
/// none. Callers hold the lock of the map while they call it, so the text they
/// set is the text of the map they read.
fn pending_notice_of(pending: &PodHandover) -> Option<String> {
	let mut lines: Vec<String> = pending
		.iter()
		.flat_map(|(container, (service, volumes))| {
			volumes.iter().map(move |(destination, mount)| {
				format!(
					"  {service} ({container}): {destination} is in volume {name}; \
					 `podman volume inspect {name}` shows its data",
					name = mount.name
				)
			})
		})
		.collect();
	if lines.is_empty() {
		return None;
	}
	lines.sort();
	Some(format!(
		"the pod was removed before these anonymous volumes were attached to a container \
		 again, and the data is still in them:\n{}",
		lines.join("\n")
	))
}

#[cfg(all(test, unix))]
#[path = "anon_volumes/handover_tests.rs"]
mod handover_tests;
