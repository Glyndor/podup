//! Service lifecycle commands: up, down, start, stop, restart, kill, rm, pause, unpause, run.

mod commands;
mod down;
mod execution;
mod planning;
mod run;
mod scale;
mod up;

use execution::drop_recheck;
pub(in crate::backends::engine) use execution::drop_recheck::ContainerTarget;
pub(in crate::backends::engine) use execution::parallel;
use planning::seed;
use planning::targets;
pub(in crate::backends::engine) use targets::{
	restart_deadline, stop_deadline, stop_timeout_param,
};

use std::collections::HashMap;

use crate::compose::types::{ComposeFile, Service};
use crate::error::Result;
use crate::libpod::API_PREFIX;

pub use commands::ContainerSnapshot;
pub use run::options::{RunOptions, RunOverrides};
pub use targets::validate_stop_timeout;

use crate::engine::Engine;

/// What `up` knows about a container the project already has, read once from
/// the container list before any work starts.
///
/// Two facts decide whether the container is left alone or replaced, and they
/// answer different questions. The config hash says whether the compose
/// definition changed. The image ID says whether the image the container is
/// bound to is still the one its service resolves to, which the hash cannot:
/// a rebuild, a `pull`, or a `podman tag` moves the name and leaves the hash
/// untouched. docker compose recreates on either (measured on v5.3.1: an
/// unchanged `build:` service stays `Running`; retagging its image, or
/// rebuilding it out of band, gets `Recreate`). Before #1620 podup approximated
/// the second question with "does the service have a `build:` key", which
/// recreated every build service on every `up` and never noticed a retagged
/// `image:` one.
pub(crate) struct ExistingContainer {
	/// The `podup.config-hash` label, absent on a container podup did not
	/// create or one from before the label existed. Absent never matches, so
	/// such a container is recreated.
	config_hash: Option<String>,
	/// The 64-hex ID of the image the container was created from.
	image_id: String,
	/// The `podup.service` label, when present. Carried alongside the bulk
	/// project's container list so the scale-reconciliation step in `run_up`
	/// can filter the same in-memory snapshot instead of issuing one
	/// per-service `/containers/json` against an already-fetched data set
	/// (#1747).
	service: Option<String>,
	/// The `podup.oneoff=true` label, set on every container `run` creates.
	///
	/// A one-off container shares the service label with the service's
	/// replicas but is not one of them: its name carries the run's PID
	/// instead of a replica index, so the scale reconciliation would read it
	/// as a surplus replica and stop and delete it, taking its writable layer
	/// with it. The label is the only reliable marker; the name is not
	///.
	oneoff: bool,
	/// The pod the container is a member of, empty outside every pod. A
	/// container keeps its place only when it is in the pod the file asks for.
	pub(crate) pod_name: String,
	/// The `podup.working_dir` label: the directory the container was created from,
	/// absent on a container from before the label existed.
	working_dir: Option<String>,
}

impl ExistingContainer {
	/// The bulk project snapshot, built from one container-list response.
	///
	/// Every container the project owns is keyed by its name, carrying the
	/// three facts the rest of `up` needs: the config hash that decides
	/// whether it can be left in place, the image it is bound to, and the
	/// service it belongs to. The `podup.oneoff` label rides along so the
	/// scale reconciliation can tell a one-off `run` container apart from a
	/// replica of the same service.
	pub(crate) fn snapshot(
		entries: &[crate::libpod::types::container::ContainerListEntry],
	) -> HashMap<String, ExistingContainer> {
		let mut existing: HashMap<String, ExistingContainer> = HashMap::new();
		for entry in entries {
			// A container that only inherited podup's labels from its image is
			// not one of this project's, so `up` neither reuses nor replaces it.
			if !entry.is_podup_container() {
				continue;
			}
			let config_hash = entry.labels.get("podup.config-hash").cloned();
			let service = entry.labels.get("podup.service").cloned();
			let oneoff = entry
				.labels
				.get("podup.oneoff")
				.is_some_and(|v| v == "true");
			let working_dir = entry
				.labels
				.get(crate::engine::objects::working_dir::WORKING_DIR_LABEL)
				.cloned();
			for raw in &entry.names {
				existing.insert(
					raw.trim_start_matches('/').to_string(),
					ExistingContainer {
						config_hash: config_hash.clone(),
						image_id: entry.image_id.clone(),
						service: service.clone(),
						oneoff,
						pod_name: entry.pod_name.clone(),
						working_dir: working_dir.clone(),
					},
				);
			}
		}
		existing
	}
}

/// What one service's image tag resolves to, asked at most once for all of that
/// service's replicas: the replica that gets to the comparison first makes the
/// request and the others read its answer. Twenty-one replicas of one image
/// used to be twenty-one identical inspects (#1759).
///
/// Lifetime: created after this service's own image acquisition has finished,
/// so it does not span this service's pull or build, and dropped with this
/// service's replica loop, so it does not span another `up` invocation (each
/// call to `up_one_service` makes a fresh one). It is not shared between
/// services.
///
/// Services within one dependency level start concurrently, so the cell CAN
/// overlap a sibling service in the same level that pulls or builds the same
/// tag while this service's replicas are running. When that happens either
/// all of this service's replicas see the move or none do, and the next `up`
/// catches it. Before the change a move that landed during the loop was
/// already missed by every replica that had inspected before it, and that
/// mixed-answer behaviour is what is being narrowed here (#1759).
///
/// A pull or a build of the tag is exactly what moves it, and an answer that
/// outlived the replica loop would make `up` stop noticing a moved tag. That
/// was tried with the ID the prefetch stage had fetched, and the two live
/// retag tests (`recreate_on_image`, `x_podman_autoupdate`) refused it.
///
/// Only an answer is kept. A failed inspect fails the replica that made it, as
/// it always did, and the next replica asks again.
pub(crate) type ResolvedImage = tokio::sync::OnceCell<Option<String>>;

impl Engine {
	/// Start all services defined in the compose file, creating containers that do not exist.
	pub async fn up(&self, file: &ComposeFile) -> Result<()> {
		self.up_with_options(file, false, &[], &[], false, false, false, false)
			.await
	}

	/// Start a container by name. Used when `up` leaves an unchanged container in
	/// place but wants to ensure it is running. "Already in the desired state"
	/// (304) and "no such container" (404) are idempotent no-ops, matching
	/// [`Self::run_lifecycle_op`]; any other failure (e.g. the container's
	/// published port is now taken) propagates instead of being swallowed.
	pub(crate) async fn ensure_started(&self, container_name: &str) -> Result<()> {
		let path = format!(
			"{API_PREFIX}/containers/{}/start",
			crate::libpod::urlencoded(container_name)
		);
		match self.client.post_empty_ok(&path).await {
			Ok(()) => Ok(()),
			Err(e) if e.is_status(404) => {
				tracing::debug!("{container_name}: start skipped ({e})");
				Ok(())
			}
			Err(e) => Err(crate::error::ComposeError::Podman(e)),
		}
	}

	/// Whether the existing container named `container_name` can be left in
	/// place: its recorded config hash equals `new_hash`, and the image it is
	/// bound to is still the one `service` resolves to now. When the service mounts
	/// a relative path, it must also have been created from this directory.
	///
	/// The second half is what the hash cannot see, and it applies to every
	/// service rather than only to `build:` ones. A `build:` service is the
	/// common case (a rebuild moves the tag), but `up --pull always` and a
	/// `podman tag` move an `image:` service's tag exactly the same way, and
	/// docker compose recreates on both (measured on v5.3.1). One image inspect
	/// per service with an unchanged replica is the cost (see [`ResolvedImage`]);
	/// the alternative was the pre-#1620 rule of recreating every `build:`
	/// service on every `up`, which destroyed the writable layer for nothing.
	///
	/// A tag that resolves to nothing, or a container without a recorded image,
	/// counts as changed: the fail-closed answer is the recreate, which is what
	/// the old rule did unconditionally.
	async fn unchanged(
		&self,
		container_name: &str,
		name: &str,
		service: &Service,
		existing: &HashMap<String, ExistingContainer>,
		new_hash: &str,
		resolved: &ResolvedImage,
	) -> Result<bool> {
		let Some(container) = existing.get(container_name) else {
			return Ok(false);
		};
		if container.config_hash.as_deref() != Some(new_hash) {
			return Ok(false);
		}
		// A relative bind resolves against the directory the project runs from, and the
		// hash does not hold that directory. A container made from another directory
		// mounts that directory's files, so it is replaced.
		if crate::engine::volume_mounts::has_relative_bind(service)
			&& container
				.working_dir
				.as_deref()
				.is_some_and(|dir| dir != self.working_dir_label())
		{
			return Ok(false);
		}
		if container.image_id.is_empty() {
			return Ok(false);
		}
		let resolved = resolved
			.get_or_try_init(|| async {
				let tag = self.service_image_tag(name, service);
				self.image_id(&tag).await
			})
			.await?;
		Ok(resolved.as_deref() == Some(container.image_id.as_str()))
	}
}

/// Build the libpod container-removal path. `force` always terminates a running
/// container; with `remove_volumes` it also reclaims the anonymous volumes the
/// container owns (`podman rm -v` / `docker compose down -v` semantics). That is
/// the only way image `VOLUME` directives and short-form anonymous volumes get
/// removed: podup never names or labels them, so they cannot be enumerated and
/// deleted the way declared top-level volumes are.
pub(super) fn container_rm_path(name: &str, remove_volumes: bool, force: bool) -> String {
	let force_str = if force { "true" } else { "false" };
	let with_volumes = if remove_volumes { "&volumes=true" } else { "" };
	format!(
		"{API_PREFIX}/containers/{}?force={force_str}{with_volumes}",
		crate::libpod::urlencoded(name),
	)
}

#[cfg(test)]
mod libpod_endpoint_query_tests;

#[cfg(test)]
mod umask_tests;

#[cfg(test)]
mod snapshot_tests;

#[cfg(all(test, unix))]
mod unchanged_tests;
