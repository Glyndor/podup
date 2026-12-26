//! Teardown: `down`, and the image removal that `down --rmi` performs.
//!
//! Split from `lifecycle/mod.rs`, which keeps the startup half. The two directions do
//! not share code beyond the level resolution they each invert, and holding
//! them apart keeps either one readable on its own.

mod label;
mod pre_start_steps;

use std::collections::HashSet;

use crate::compose::types::ComposeFile;
use crate::engine::network::resolve_network_name;
use crate::engine::Engine;
use crate::error::Result;
use crate::libpod::API_PREFIX;

use crate::engine::lifecycle::parallel;

impl Engine {
	/// Stop and remove all containers for the project. Does not remove volumes unless `remove_volumes` is set.
	pub async fn down(&self, file: &ComposeFile) -> Result<()> {
		self.down_with_options(file, false).await
	}

	/// Stop and remove services in reverse dependency order. Optionally removes named volumes and orphaned containers.
	pub async fn down_with_options(&self, file: &ComposeFile, remove_volumes: bool) -> Result<()> {
		self.down_selected(file, remove_volumes, &[]).await
	}

	/// Like [`Engine::down_with_options`], limited to `services` when the slice
	/// is not empty: only the containers of those services are stopped and
	/// removed. Networks, the pod, volumes and internal secrets are shared with
	/// the services left running, so a partial teardown never touches them; the
	/// caller refuses `remove_volumes` together with a selection. A name the
	/// file does not declare is [`crate::error::ComposeError::ServiceNotFound`], raised before
	/// the engine is asked anything.
	pub async fn down_selected(
		&self,
		file: &ComposeFile,
		remove_volumes: bool,
		services: &[String],
	) -> Result<()> {
		// The containers of a job (a `run` of it, or one started for a job that
		// depends on it) carry the project label and the job's name as their
		// service, so they are swept like a service's: the teardown works on the
		// file with its jobs listed as services.
		let with_jobs;
		let file = if file.jobs.is_empty() {
			file
		} else {
			with_jobs = crate::compose::jobs::with_jobs_as_services(file);
			&with_jobs
		};
		let whole_project = services.is_empty();
		if whole_project {
			self.warn_if_project_used_elsewhere().await;
		}
		if let Some(missing) = services.iter().find(|s| !file.services.contains_key(*s)) {
			return Err(crate::error::ComposeError::ServiceNotFound(missing.clone()));
		}
		let mut levels = crate::compose::resolve_levels(file)?;
		if !whole_project {
			for level in &mut levels {
				level.retain(|name| services.contains(name));
			}
			levels.retain(|level| !level.is_empty());
		}
		// Teardown inverts startup: a dependent must stop before the service it
		// depends on, so the dependency levels `up` would walk front-to-back are
		// walked back-to-front here (the same inversion the other lifecycle
		// commands' level walk uses, see `parallel/mod.rs`).
		levels.reverse();

		// Prefetch every project container once and group by service, instead of
		// one container-list round-trip per service (S+1 → 1 for the level walk).
		// A pre_start step is grouped under its own step label, so it is moved
		// under the service that owns it: a step an interrupted `up` left behind
		// is then torn down with that service.
		let mut live_by_service = self.live_project_replicas().await?;
		let declared: HashSet<&str> = file.services.keys().map(String::as_str).collect();
		pre_start_steps::adopt_pre_start_steps(&mut live_by_service, &declared);

		// Seed from the containers Podman actually has, walked in the same
		// reversed level order the teardown below uses, so the board predicts
		// what will happen rather than what the file describes. A service in the
		// file that was never created must not sit on the board as a row that
		// never moves.
		let live_order: Vec<String> = levels
			.iter()
			.flatten()
			.filter_map(|svc| live_by_service.get(svc))
			.flatten()
			.cloned()
			.collect();
		crate::ui::progress::begin(if whole_project {
			self.down_resources(file, &live_order, remove_volumes)
		} else {
			live_order
				.iter()
				.map(|name| (crate::ui::progress::Kind::Container, name.clone()))
				.collect()
		});

		// Best-effort across every level/container/network/volume so one failure
		// never leaves the rest of the teardown undone, but the first real
		// REMOVAL failure is remembered and returned at the end instead of being
		// swallowed into a warning: a `down` whose container/network/volume
		// removal genuinely fails (storage error, active exec session) must exit
		// non-zero, not print a warning and exit 0 (#598). A stalled or failed
		// `stop` does NOT count towards this: the force-remove below SIGKILLs the
		// container regardless (see `container_rm_path`), so only the removal
		// outcome is aggregated. A 404 (already gone) stays an idempotent no-op
		// throughout.
		//
		// Levels are walked strictly in order: every container in one level is
		// attempted before the next level starts, preserving the dependency
		// inversion above, but the containers *within* one level tear down
		// concurrently via `join_bounded`, which returns results in input
		// (service, then container) order rather than completion order. That
		// keeps "the first error" deterministic regardless of which container
		// happens to finish first: `first_error` picks the earliest in that
		// fixed order, and since levels themselves are visited in a fixed
		// sequence, only the first level with any failure can ever set
		// `first_err`, so a later level's failure is never mistaken for "first".
		let mut first_err: Option<crate::error::ComposeError> = None;

		for level in &levels {
			let futs = level.iter().flat_map(|name| {
				let service = &file.services[name];
				let grace = self.grace_period_secs(service);
				// Act only on containers Podman actually has. A defined-but-never-
				// created service (or one already torn down) has no live
				// containers, so it contributes nothing here rather than
				// synthesizing predicted names and POSTing stop/rm to them:
				// those 404 and, pre-fix, leaked warnings. docker compose
				// enumerates by label and treats "nothing there" as a quiet
				// idempotent no-op (#758).
				live_by_service
					.get(name)
					.filter(|live| !live.is_empty())
					.into_iter()
					.flatten()
					.map(move |container_name| {
						self.teardown_one_container(
							container_name,
							grace,
							&service.pre_stop,
							remove_volumes,
						)
					})
			});
			if let Some(e) = parallel::first_error(parallel::join_bounded(futs).await) {
				first_err.get_or_insert(e);
			}
		}

		// Scaled replicas (`up --scale`/`scale`) carry the `podup.service` label
		// of a service still in the file, so the level walk above already swept
		// them via `live_by_service`. Orphan containers of services *removed* from
		// the file are deliberately NOT touched here: docker compose only reaps
		// them under `--remove-orphans`, which the dispatch layer handles via
		// `remove_orphans` before teardown. Removing them unconditionally here
		// made that flag a no-op.

		// `x-podman-pod`: remove the pod (and its infra container) after the
		// project's containers are gone and before the network sweep. `down`
		// without the extension is unchanged.
		if whole_project {
			if file
				.podman_pod()
				.map_err(crate::error::ComposeError::Unsupported)?
			{
				if let Err(e) = self.remove_pod().await {
					// Carry on: the networks and volumes below are still this
					// project's to remove, and the failure is reported at the end.
					first_err.get_or_insert(e);
				}
			} else if let Some(e) = self.remove_project_pods_by_label().await {
				// The file no longer declares a pod, but one `up` made from an
				// earlier version of it may still run, and it keeps the project
				// network in use. The sweep is by `podup.project` label, so it
				// only touches this project's pods.
				first_err.get_or_insert(e);
			}
		}

		let no_networks = Default::default();
		let networks = if whole_project {
			&file.networks
		} else {
			&no_networks
		};
		for (key, config) in networks {
			let external = config.as_ref().and_then(|c| c.external).unwrap_or(false);
			if external {
				continue;
			}
			let network_name = resolve_network_name(key, file, &self.project);
			let net_path = format!(
				"{API_PREFIX}/networks/{}",
				crate::libpod::urlencoded(&network_name),
			);
			// Project boundary: never remove a network labelled for another
			// project. The compose file declares a `name:` (or accepts the
			// `<project>_<key>` default), and either can coincide with a
			// network that another podup stack owns. With the owner's
			// containers stopped, libpod would happily honour the DELETE;
			// the guard fires before the request lands so it cannot. An
			// unlabelled network is also refused (the label is the only
			// ownership evidence; "no one owns it" is not a safe state to
			// delete from). A 404 below means there was nothing to remove
			// in the first place, so the guard is moot and the row is
			// reported `Absent`.
			let owner = match self.inspect_network_owner(&network_name).await {
				Ok(owner) => owner,
				Err(e) => {
					crate::ui::progress_line("Network", &network_name, "Failed");
					first_err.get_or_insert(e);
					continue;
				}
			};
			if let Err(e) = self.require_owned("network", &network_name, &owner) {
				// Refuse this network, not the rest of the teardown: the volumes and
				// the other networks below are still the project's to remove.
				crate::ui::progress_line("Network", &network_name, "Failed");
				first_err.get_or_insert(e);
				continue;
			}
			// `delete_existed`, not `delete_ok`: this loop walks the networks the
			// compose file *declares*, which is not the same set as the networks
			// that exist. `delete_ok` throws away the boolean that tells the two
			// apart, so every 404 arrived here as `Ok(())` and was announced as a
			// removal: measured on a project that had never been created,
			// `down -v` reported removing two networks and a volume, none of
			// which had ever existed. The `Err(404)` arm below was unreachable
			// for the same reason: the layer underneath had already turned the
			// 404 into a success.
			crate::ui::progress::start("Network", &network_name, "Removing");
			match self.client.delete_existed(&net_path).await {
				Ok(true) => crate::ui::progress_line("Network", &network_name, "Removed"),
				// The network was already gone (404), so nothing to do, but the row
				// has to close, or the live board leaves it spinning on
				// `Removing` forever (#1347).
				Ok(false) => crate::ui::progress_line("Network", &network_name, "Absent"),
				// A container outside the project still uses the network. The
				// rest of the teardown went through, so this is a warning, not a
				// failed `down`.
				Err(e) if e.is_network_in_use() => {
					tracing::warn!("network {network_name} is still in use, left in place: {e}");
					crate::ui::progress_line("Network", &network_name, "In use");
				}
				Err(e) => {
					tracing::warn!("could not remove network {network_name}: {e}");
					// Close the row visibly: a `down` whose removal genuinely
					// failed previously hid the failure behind a spinner (#1347).
					crate::ui::progress_line("Network", &network_name, "Failed");
					first_err.get_or_insert(crate::error::ComposeError::Podman(e));
				}
			}
		}

		// Sweep any remaining project networks by label: the implicit
		// `<project>_default` (present only when the file was normalized), or a
		// network whose compose key changed, mirroring the container sweep so
		// teardown is complete regardless of how the file was parsed. Only
		// podup-labelled networks match, and a network this file declares
		// `external: true` is kept out of the sweep even when it carries the
		// label: another file of the project may create it. This is a catch-all
		// on top of the file-driven network loop above, and nothing else walks
		// these networks: a listing or removal failure here is a real teardown
		// failure, so it joins `first_err` too.
		if whole_project {
			let mut external_networks = HashSet::new();
			for (key, config) in &file.networks {
				let external = config.as_ref().and_then(|c| c.external).unwrap_or(false);
				if external {
					external_networks.insert(resolve_network_name(key, file, &self.project));
				}
			}
			if let Some(e) = self
				.remove_project_networks_by_label(&external_networks)
				.await
			{
				first_err.get_or_insert(e);
			}
		}

		if remove_volumes && whole_project {
			for (key, config) in &file.volumes {
				let external = config.as_ref().and_then(|c| c.external).unwrap_or(false);
				if external {
					continue;
				}
				let volume_name = config
					.as_ref()
					.and_then(|c| c.name.as_deref())
					.map(|s| s.to_string())
					.unwrap_or_else(|| format!("{}_{}", self.project, key));
				let vol_path = format!(
					"{API_PREFIX}/volumes/{}",
					crate::libpod::urlencoded(&volume_name),
				);
				// See the network loop above: only a delete that found something
				// may be reported, and a volume is the object where a false
				// "Removed" is worst: it names data the operator believes is
				// gone.
				// Project boundary, as for networks: a volume this project did not
				// label is not removed, even when its name matches a declared one.
				let owner = match self
					.object_owner("volumes", &volume_name, &["/Labels", "/labels"])
					.await
				{
					Ok(owner) => owner,
					Err(e) => {
						crate::ui::progress_line("Volume", &volume_name, "Failed");
						first_err.get_or_insert(e);
						continue;
					}
				};
				if let Err(refused) = self.require_owned("volume", &volume_name, &owner) {
					crate::ui::progress_line("Volume", &volume_name, "Failed");
					first_err.get_or_insert(refused);
					continue;
				}
				crate::ui::progress::start("Volume", &volume_name, "Removing");
				match self.client.delete_existed(&vol_path).await {
					Ok(true) => crate::ui::progress_line("Volume", &volume_name, "Removed"),
					// The volume was already gone (404), so nothing to do, but the
					// row has to close, or the live board leaves it spinning on
					// `Removing` forever (#1347).
					Ok(false) => crate::ui::progress_line("Volume", &volume_name, "Absent"),
					Err(e) => {
						tracing::warn!("could not remove volume {volume_name}: {e}");
						// A `down -v` whose volume removal genuinely failed
						// previously hid the failure behind a spinner (#1347).
						crate::ui::progress_line("Volume", &volume_name, "Failed");
						first_err.get_or_insert(crate::error::ComposeError::Podman(e));
					}
				}
			}
		}

		// Internal native secrets are podup-owned (not user data), so remove
		// them unconditionally, independent of `remove_volumes`.
		let secrets = if whole_project {
			self.remove_internal_secrets(file).await
		} else {
			Ok(())
		};

		// Close the board before returning, on every path: the region hides the
		// cursor and an early `?` would leave the terminal without one.
		crate::ui::progress::end();
		secrets?;

		if let Some(e) = first_err {
			return Err(e);
		}
		Ok(())
	}

	/// Remove the images used by the project's services (`down --rmi`). With
	/// `local_only`, only images of services that build locally and set no
	/// `image:` of their own are removed, matching `docker compose down --rmi
	/// local` ("only images that don't have a custom tag").
	pub async fn remove_service_images(&self, file: &ComposeFile, local_only: bool) -> Result<()> {
		// `--rmi` covers the images of jobs as well as of services.
		let with_jobs;
		let file = if file.jobs.is_empty() {
			file
		} else {
			with_jobs = crate::compose::jobs::with_jobs_as_services(file);
			&with_jobs
		};
		// Aggregate like every sibling loop in this teardown: complete the sweep,
		// then report the first real failure. Warning and returning Ok meant
		// `down --rmi` exited 0 having left images behind.
		let mut first_err: Option<crate::error::ComposeError> = None;
		for (name, service) in &file.services {
			let builds_locally = service.build.is_some();
			// `local` is the images without a custom tag: a service that builds
			// and also sets `image:` has chosen its own tag, so it stays. Only
			// a service that builds with no `image:` has the generated name.
			if local_only && (!builds_locally || service.image.is_some()) {
				continue;
			}
			let image = match &service.image {
				Some(img) => img.clone(),
				None if builds_locally => self.service_image_tag(name, service),
				None => continue,
			};
			// Do NOT force: a force-removal cascades to every container using the
			// image, including ones owned by other compose projects that share it
			// (e.g. two stacks both on `nginx:latest`). docker compose leaves an
			// in-use image in place, so an "in use" conflict is a skip, not a
			// failure.
			let path = format!(
				"{API_PREFIX}/images/{}",
				crate::libpod::image_urlencoded(&image),
			);
			match self.client.delete_ok(&path).await {
				Ok(_) => crate::ui::progress_line("Image", &image, "Removed"),
				Err(e) if e.is_status(404) => {}
				Err(e) if e.is_image_in_use() => {
					tracing::debug!(
						"image {} is still in use; skipping removal",
						crate::errors::redact::redact_label(&image)
					)
				}
				Err(e) => {
					tracing::warn!(
						"could not remove image {}: {e}",
						crate::errors::redact::redact_label(&image)
					);
					first_err.get_or_insert(crate::error::ComposeError::Podman(e));
				}
			}
		}
		first_err.map_or(Ok(()), Err)
	}
}

#[cfg(test)]
mod teardown_tests;

#[cfg(test)]
mod label_tests;

#[cfg(all(test, unix))]
mod job_tests;

#[cfg(all(test, unix))]
mod network_in_use_tests;

#[cfg(all(test, unix))]
mod pod_sweep_tests;

#[cfg(all(test, unix))]
mod rmi_local_tests;

#[cfg(all(test, unix))]
mod inherited_labels_tests;

#[cfg(all(test, unix))]
mod pre_start_leftover_tests;

#[cfg(all(test, unix))]
mod external_network_tests;
