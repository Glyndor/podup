//! Pod lifecycle glue: ensure the project's pod exists and matches the
//! current compose file, recreating it when the hash differs.

use crate::compose::types::ComposeFile;
use crate::error::Result;
use crate::libpod::API_PREFIX;

use crate::backends::engine::objects::ownership::Owner;
use crate::engine::Engine;

/// What the project's pod is, compared with the hash the file gives it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PodState {
	/// No pod carries the project's name.
	Absent,
	/// The pod carries the hash the file gives it.
	Current,
	/// The pod carries another hash, so it has to be recreated.
	Stale,
}

impl Engine {
	/// Ensure the project's pod exists with the current hash, recreating it
	/// when it differs. Called by `up`/`create` after networks and volumes
	/// are pre-created, before any container is started.
	/// Returns `true` when the pod was recreated. A recreate removes every
	/// member container with it, so a caller that listed the project's
	/// containers before this call must forget that list.
	pub(crate) async fn ensure_pod(
		&self,
		file: &ComposeFile,
		parsed_ports: &[Vec<crate::ports::ParsedPort>],
	) -> Result<bool> {
		for (name, service) in &file.services {
			if let Some(text) = service.umask.as_deref() {
				crate::compose::types::service::umask::validate_runtime(name, text)?;
			}
		}
		// The pod's shared-memory mount is shared by every member, so a
		// disagreement has to be visible even when the existing pod is
		// reused without being recreated.
		// What a service asked of a network that the pod cannot give it is said on
		// every `up` for the same reason.
		let shm = super::pod_shm_size(file).warning;
		let options = super::pod_network_options_of(file, &self.project).warnings;
		for warning in shm.into_iter().chain(options) {
			tracing::warn!("{warning}");
		}
		let desired_hash = super::pod_config_hash(parsed_ports, file, &self.project);
		match self.pod_state(&desired_hash).await? {
			PodState::Current => Ok(false),
			PodState::Absent => {
				crate::ui::progress::start("Pod", &self.project, "Creating");
				self.create_pod_now(file, parsed_ports, &desired_hash)
					.await?;
				crate::ui::progress_line("Pod", &self.project, "Created");
				Ok(false)
			}
			PodState::Stale => {
				self.refuse_foreign_members().await?;
				crate::ui::progress::start("Pod", &self.project, "Recreating");
				// Removing the pod with `force=true` also removes every member
				// container, which is why the callers check before any change that
				// every service that had a container is created again.
				let del_path = format!(
					"{API_PREFIX}/pods/{}?force=true",
					crate::libpod::urlencoded(&self.project),
				);
				self.client.delete_ok(&del_path).await?;
				self.announce_pod_handover();
				self.create_pod_now(file, parsed_ports, &desired_hash)
					.await?;
				crate::ui::progress_line("Pod", &self.project, "Recreated");
				Ok(true)
			}
		}
	}

	/// What the project's pod is, compared with the hash the file gives it.
	pub(crate) async fn pod_state(&self, desired_hash: &str) -> Result<PodState> {
		let inspect_path = format!(
			"{API_PREFIX}/pods/{}/json",
			crate::libpod::urlencoded(&self.project),
		);
		match self
			.client
			.get_json::<crate::libpod::types::pod::PodInspect>(&inspect_path)
			.await
		{
			Ok(inspect) => {
				// A pod that merely shares the project's name is not ours to reuse
				// or to remove with `force=true`: that takes every container in it.
				let owner = inspect
					.labels
					.get("podup.project")
					.map_or(Owner::Unlabelled, |p| Owner::Project(p.clone()));
				self.require_owned("pod", &self.project, &owner)?;
				// podup writes the hash label with the project label on every pod it
				// creates. A pod that has only the project label is not one of its pods,
				// and replacing it would remove every container in it, so it is refused.
				// An empty hash is not one podup writes, so it is read as no hash at all.
				let Some(recorded) = inspect
					.labels
					.get(super::POD_HASH_LABEL)
					.filter(|hash| !hash.is_empty())
				else {
					return Err(crate::error::ComposeError::Unsupported(format!(
						"pod '{}' is labelled podup.project but carries no {}; refusing to replace it, since replacing it removes every container in it. Remove it by hand to let this project create its pod.",
						self.project,
						super::POD_HASH_LABEL,
					)));
				};
				Ok(if recorded.as_str() == desired_hash {
					PodState::Current
				} else {
					PodState::Stale
				})
			}
			Err(e) if e.is_status(404) => Ok(PodState::Absent),
			Err(e) => Err(crate::error::ComposeError::Podman(e)),
		}
	}

	async fn create_pod_now(
		&self,
		file: &ComposeFile,
		parsed_ports: &[Vec<crate::ports::ParsedPort>],
		hash: &str,
	) -> Result<()> {
		let spec = super::build_pod_spec_with_hash(&self.project, file, parsed_ports, hash);
		let path = format!("{API_PREFIX}/pods/create");
		// libpod returns `{"Id":"..."}`; we do not use the id (the pod is
		// addressed by name), but parsing it through serde keeps the wire
		// shape pinned.
		let _resp: serde_json::Value = self
			.client
			.post_json(&path, &spec)
			.await
			.map_err(crate::error::ComposeError::Podman)?;
		Ok(())
	}

	/// Remove the project's pod, if it exists. Called by `down` after the
	/// project's containers are removed.
	pub(crate) async fn remove_pod(&self) -> Result<()> {
		let owner = self
			.object_owner("pods", &self.project, &["/Labels", "/labels"])
			.await?;
		if owner == Owner::Absent {
			crate::ui::progress_line("Pod", &self.project, "Absent");
			return Ok(());
		}
		self.require_owned("pod", &self.project, &owner)?;
		// A pod that holds a container of another project, or of none, stays: the
		// removal would take that container with it.
		let foreign = self.foreign_pod_members(&self.project).await?;
		if !foreign.is_empty() {
			tracing::warn!(
				"pod {} is left in place: it holds {}, which {} not part of project {}",
				self.project,
				foreign.join(", "),
				if foreign.len() == 1 { "is" } else { "are" },
				self.project
			);
			crate::ui::progress_line("Pod", &self.project, "Kept");
			return Ok(());
		}
		let path = format!(
			"{API_PREFIX}/pods/{}?force=true",
			crate::libpod::urlencoded(&self.project),
		);
		match self.client.delete_existed(&path).await {
			Ok(true) => crate::ui::progress_line("Pod", &self.project, "Removed"),
			Ok(false) => crate::ui::progress_line("Pod", &self.project, "Absent"),
			Err(e) => {
				tracing::warn!("could not remove pod {}: {e}", self.project);
				crate::ui::progress_line("Pod", &self.project, "Failed");
				// The pod is still there. `down` must not report success for it.
				return Err(crate::error::ComposeError::Podman(e));
			}
		}
		// `down --remove-orphans` sweeps by the `podup.project` label and is
		// already covered by `remove_project_pods_by_label` in this module.
		Ok(())
	}
}

impl Engine {
	/// Sweep every pod carrying the project's `podup.project` label, a pod
	/// left behind by a crashed `up`, or any other pod the project owns.
	/// Mirrors the network/volume sweeps `down` already does by label.
	pub(crate) async fn remove_project_pods_by_label(&self) -> Option<crate::error::ComposeError> {
		let list_path = format!(
			"{API_PREFIX}/pods/json?filters={}",
			self.project_label_filter_encoded(),
		);
		let pods = match self
			.client
			.get_json::<Vec<serde_json::Value>>(&list_path)
			.await
		{
			Ok(pods) => pods,
			// A daemon with nothing to list may answer 404; that is empty,
			// not a failure.
			Err(e) if e.is_status(404) => return None,
			Err(e) => return Some(crate::error::ComposeError::Podman(e)),
		};
		let mut first_err = None;
		for pod in pods {
			let Some(name) = pod.get("Name").and_then(|n| n.as_str()) else {
				continue;
			};
			let foreign = match self.foreign_pod_members(name).await {
				Ok(foreign) => foreign,
				Err(e) => {
					first_err.get_or_insert(e);
					continue;
				}
			};
			if !foreign.is_empty() {
				tracing::warn!(
					"pod {name} is left in place: it holds {}, which {} not part of project {}",
					foreign.join(", "),
					if foreign.len() == 1 { "is" } else { "are" },
					self.project
				);
				continue;
			}
			let del = format!(
				"{API_PREFIX}/pods/{}?force=true",
				crate::libpod::urlencoded(name),
			);
			match self.client.delete_existed(&del).await {
				Ok(true) => crate::ui::progress_line("Pod", name, "Removed"),
				Ok(false) => {}
				Err(e) => {
					tracing::warn!("could not remove pod {name}: {e}");
					first_err.get_or_insert(crate::error::ComposeError::Podman(e));
				}
			}
		}
		first_err
	}
}

#[cfg(test)]
#[path = "ensure_umask_tests.rs"]
mod ensure_umask_tests;
