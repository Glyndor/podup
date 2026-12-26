//! What a run may do to the project's pod when the pod's configuration changed,
//! or when `x-podman-pod` is turned off.
//!
//! The pod is removed together with its member containers, so the removal is
//! allowed only when the run also creates again every service that had a
//! container in the pod. The check runs before anything is created, and the
//! anonymous volumes of the containers it covers are read here, before the pod
//! is removed, so that their replacements can take them back.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::PoisonError;

use crate::compose::types::ComposeFile;
use crate::engine::lifecycle::ExistingContainer;
use crate::engine::pod::PodState;
use crate::engine::Engine;
use crate::error::{ComposeError, Result};

/// The suffix of the name a replacement is created under, see the workload's
/// container module.
const STAGING_SUFFIX: &str = "-podup-new";

/// The name a container's anonymous volumes are handed over under. A staging
/// twin of a replica is filed under that replica's name, which its replacement
/// takes the volumes from. When the replica is still there, the twin keeps its
/// own name, so its volumes stay named as left behind.
fn handover_key(name: &str, existing: &HashMap<String, ExistingContainer>) -> String {
	match name.strip_suffix(STAGING_SUFFIX) {
		Some(replica) if !existing.contains_key(replica) => replica.to_string(),
		_ => name.to_string(),
	}
}

impl Engine {
	/// Refuses a stale pod that this run would replace without creating again
	/// every service that has a container in it. A refusal changes nothing.
	pub(in crate::backends::engine::lifecycle) async fn guard_stale_pod(
		&self,
		file: &ComposeFile,
		parsed_ports: &[Vec<crate::ports::ParsedPort>],
		creates: &HashSet<String>,
		existing: &HashMap<String, ExistingContainer>,
		no_recreate: bool,
	) -> Result<()> {
		let desired = crate::engine::pod::pod_config_hash(parsed_ports, file, &self.project);
		if self.pod_state(&desired).await? != PodState::Stale {
			return Ok(());
		}
		if no_recreate {
			return Err(ComposeError::Unsupported(format!(
				"pod \"{}\" was made from another configuration, and this run keeps the containers \
				 as they are, so it cannot replace the pod; run `podup up -d` to apply the change",
				self.project
			)));
		}
		self.refuse_unaccounted_members(existing).await?;
		let subject = format!(
			"pod \"{}\" was made from another configuration",
			self.project
		);
		self.guard_members(file, creates, existing, &subject, true)
			.await
	}

	/// Decides whether the project's pod is removed because `x-podman-pod` is
	/// off and a container of the project is still in it. Such a removal is
	/// allowed under the same rule as a stale pod, and returns `true` when the
	/// pod has to be removed. A run with `--no-recreate` keeps every container
	/// where it is, pod included, and removes nothing.
	pub(in crate::backends::engine::lifecycle) async fn guard_pod_removal(
		&self,
		file: &ComposeFile,
		creates: &HashSet<String>,
		existing: &HashMap<String, ExistingContainer>,
		no_recreate: bool,
	) -> Result<bool> {
		let in_pod = existing.values().any(|c| c.pod_name == self.project);
		if no_recreate || !in_pod {
			return Ok(false);
		}
		self.refuse_unaccounted_members(existing).await?;
		let subject = format!(
			"x-podman-pod is off, so the pod \"{}\" is removed",
			self.project
		);
		// A one-off container of `podup run` is a member too, and no service
		// replaces it. A stopped one goes with the pod; a running one stops the
		// removal before anything is read or removed.
		let mut one_offs: Vec<&String> = existing
			.iter()
			.filter(|(_, c)| c.oneoff && c.pod_name == self.project)
			.map(|(name, _)| name)
			.collect();
		one_offs.sort();
		for name in one_offs {
			let state = self
				.container_state(crate::engine::lifecycle::ContainerTarget::Name(
					name.as_str(),
				))
				.await?;
			// Paused is alive: only a container that has stopped for good goes with
			// the pod without being waited for.
			if let Some(state) = state.filter(|s| {
				!matches!(
					s.to_ascii_lowercase().as_str(),
					"exited" | "stopped" | "dead"
				)
			}) {
				return Err(ComposeError::Unsupported(format!(
					"{subject}, and the container {name} of podup run is {state} in it; stop it \
					 or wait for it to finish, then run again"
				)));
			}
		}
		self.guard_members(file, creates, existing, &subject, true)
			.await?;
		Ok(true)
	}

	/// Refuses when a service with a container in the pod, or an orphan container
	/// of the project, is not created again by this run, and reads the anonymous
	/// volumes of the containers this run does create again.
	///
	/// `pod_members_only` limits the check to the containers that are in the pod,
	/// which is what a removal of the pod takes with it.
	async fn guard_members(
		&self,
		file: &ComposeFile,
		creates: &HashSet<String>,
		existing: &HashMap<String, ExistingContainer>,
		subject: &str,
		pod_members_only: bool,
	) -> Result<()> {
		let covers =
			|c: &ExistingContainer| !c.oneoff && (!pod_members_only || c.pod_name == self.project);
		// Services of the project that have a container but are not created by this
		// run: one whose profile is not active, or an orphan that the file no longer
		// defines.
		let mut left: BTreeSet<&str> = BTreeSet::new();
		for (name, container) in existing {
			if !covers(container) {
				continue;
			}
			match container.service.as_deref() {
				Some(service) => {
					if !creates.contains(service) {
						left.insert(service);
					}
				}
				// A member with no service label is not one this run can create
				// again, so the removal would take it with no replacement.
				None => {
					return Err(ComposeError::Unsupported(format!(
						"{subject}, and the container {name} in it has no service label, \
						 so this run cannot create it again"
					)));
				}
			}
		}
		if !left.is_empty() {
			// The flags of the command that creates them again: the profiles that
			// enable a left-behind service, and `--remove-orphans` for an orphan.
			let mut flags: BTreeSet<String> = BTreeSet::new();
			for service in &left {
				match file.services.get(*service) {
					Some(def) => flags.extend(
						def.profiles
							.iter()
							.filter(|p| !p.is_empty())
							.map(|p| format!("--profile {p}")),
					),
					None => {
						flags.insert("--remove-orphans".to_string());
					}
				}
			}
			let mut command = String::from("podup up -d");
			for flag in &flags {
				command.push(' ');
				command.push_str(flag);
			}
			let names = left.into_iter().collect::<Vec<&str>>().join(", ");
			return Err(ComposeError::Unsupported(format!(
				"{subject}, and the containers of {names} go with it, which this run does not \
				 create again; run `{command}` to apply the change to every service"
			)));
		}
		let mut handover = HashMap::new();
		for (name, container) in existing {
			// A replica this run creates again hands its volumes over; a surplus one is
			// removed with the pod, as a scale down removes it, and the scale down keeps
			// its data volumes, so they are named here too.
			if covers(container)
				&& container
					.service
					.as_deref()
					.is_some_and(|s| creates.contains(s))
			{
				let service = container.service.clone().unwrap_or_default();
				handover.insert(
					handover_key(name, existing),
					(service, self.container_volumes(name).await?),
				);
			}
		}
		self.pod_handover
			.lock()
			.unwrap_or_else(PoisonError::into_inner)
			.extend(handover);
		Ok(())
	}

	/// Refuses a stale pod for `run`, which creates one container and does not
	/// replace the pod the other services of the project share.
	pub(in crate::backends::engine::lifecycle) async fn refuse_stale_pod(
		&self,
		file: &ComposeFile,
		parsed_ports: &[Vec<crate::ports::ParsedPort>],
	) -> Result<()> {
		let desired = crate::engine::pod::pod_config_hash(parsed_ports, file, &self.project);
		if self.pod_state(&desired).await? == PodState::Stale {
			return Err(ComposeError::Unsupported(format!(
				"pod \"{}\" was made from another configuration; run does not replace it, because \
				 that would remove the containers of the other services in it; run `podup up -d` \
				 to apply the change",
				self.project
			)));
		}
		Ok(())
	}
}

#[cfg(all(test, unix))]
#[path = "pod_gate_tests.rs"]
mod tests;

#[cfg(all(test, unix))]
#[path = "pod_gate_run_tests.rs"]
mod run_tests;
