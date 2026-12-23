//! Restart cascade of `up`: when `up` replaces an existing container, the
//! replicas of the services that declare `restart: true` on it are restarted
//! too, as the `restart` command does. The cascade set comes from the same
//! function `restart` uses. The two commands differ in two ways, both pinned by
//! tests. `up` cascades only to a service that is enabled in this run: a
//! dependent behind an inactive profile is left alone, because `up_one_service`
//! skips a service whose profile is not active, while `restart` has no profile
//! filter and would restart it. And `up` restarts only the replicas that are
//! running, where `restart` also starts a stopped one.
//!
//! Each restarted replica first runs its `pre_stop` hooks, through the same
//! `restart_one_service` that `restart` uses. The hooks and the restart request
//! that follows share one deadline, `restart_deadline`: the client's read timeout
//! (`PODUP_SOCKET_TIMEOUT`) bounds only the wait for a response head, not a
//! stream's body, so the deadline is what stops a hook that never returns from
//! holding `up` forever. A `-1` grace leaves it uncapped, as `restart` does.
//!
//! The restart is per container. A dependent replica that `up` replaced or
//! created already sees the new dependency; a replica it left as it was still
//! points at the old one, so only those are restarted.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::AtomicBool;

use crate::compose::dependencies::effective_depends_on;
use crate::compose::types::ComposeFile;
use crate::engine::lifecycle::parallel::{restart_service_set, retain_levels};
use crate::engine::lifecycle::scale::{group_by_service, is_one_off};
use crate::engine::Engine;
use crate::error::Result;

/// What `up` did to one replica of a service.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Replica {
	/// Left as it was, or started again without being replaced. Carries the
	/// container name, so a dependent can be restarted replica by replica.
	Kept(String),
	/// Created for the first time in this run.
	Created,
	/// An existing container was replaced by a new one.
	Replaced,
}

/// What `up` did to one service, folded from its replicas. The facts are kept
/// apart on purpose: a replaced replica is a cause, and a kept one is a
/// candidate, and one service can be both.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ServiceOutcome {
	/// At least one replica was replaced.
	pub(crate) replaced: bool,
	/// At least one replica was created for the first time.
	pub(crate) created: bool,
	/// The containers of the replicas that were left as they were.
	pub(crate) kept: Vec<String>,
}

impl ServiceOutcome {
	/// Fold one replica's outcome into the service's.
	pub(crate) fn absorb(&mut self, replica: Replica) {
		match replica {
			Replica::Kept(name) => self.kept.push(name),
			Replica::Created => self.created = true,
			Replica::Replaced => self.replaced = true,
		}
	}
}

/// The containers `up` must restart once its dependencies are up again: the
/// running replicas of each dependent that `up` did not replace or create.
///
/// A dependent is in the cascade of a service `up` replaced and declares
/// `restart: true` on it (one hop, as `restart` does). A service that is itself
/// a cause is restarted only where it is also a dependent of another cause.
/// `running` holds the running, non-one-off containers of each service; a
/// service not scheduled in this run has no outcome, so all its running
/// replicas count as kept. `no_deps` disables the cascade, as `restart
/// --no-deps` does.
pub(crate) fn dependents_to_restart(
	file: &ComposeFile,
	actions: &HashMap<String, ServiceOutcome>,
	enabled: &HashSet<String>,
	running: &HashMap<String, Vec<String>>,
	no_deps: bool,
) -> HashMap<String, Vec<String>> {
	let causes: Vec<String> = actions
		.iter()
		.filter(|(_, outcome)| outcome.replaced)
		.map(|(name, _)| name.clone())
		.collect();
	if causes.is_empty() || no_deps {
		// An empty target list means "every service" to `restart_service_set`,
		// so it must not be asked when nothing was replaced.
		return HashMap::new();
	}
	let (cascade, _) = restart_service_set(file, &causes, no_deps);
	let mut plan = HashMap::new();
	for name in cascade.iter() {
		if !enabled.contains(name) || !is_dependent_of(file, name, &causes) {
			continue;
		}
		let Some(live) = running.get(name) else {
			continue;
		};
		let names: Vec<String> = match actions.get(name) {
			// Scheduled in this run: only the replicas it left as they were
			// still point at the old dependency.
			Some(outcome) => live
				.iter()
				.filter(|container| outcome.kept.contains(container))
				.cloned()
				.collect(),
			// Not scheduled in this run, so nothing of it was touched.
			None => live.clone(),
		};
		if !names.is_empty() {
			plan.insert(name.clone(), names);
		}
	}
	plan
}

/// Whether `name` declares `restart: true` on one of `causes`. A cause that is
/// not a dependent of any other cause is not restarted by the cascade.
fn is_dependent_of(file: &ComposeFile, name: &str, causes: &[String]) -> bool {
	let Some(service) = file.services.get(name) else {
		return false;
	};
	let depends_on = effective_depends_on(service, &file.services);
	causes.iter().any(|cause| depends_on.restart_for(cause))
}

impl Engine {
	/// After `up` has brought its services up, restart the kept replicas of the
	/// dependents of the services it replaced. Runs inside the `up` progress
	/// board, so it does not open one of its own.
	pub(crate) async fn restart_replaced_dependents(
		&self,
		file: &ComposeFile,
		actions: &HashMap<String, ServiceOutcome>,
		enabled: &HashSet<String>,
		no_deps: bool,
	) -> Result<()> {
		// A dry run sends nothing, so it has nothing to restart.
		if self.client.is_dry_run() || !actions.values().any(|outcome| outcome.replaced) {
			return Ok(());
		}
		let running = self.running_replicas().await?;
		let plan = dependents_to_restart(file, actions, enabled, &running, no_deps);
		if plan.is_empty() {
			return Ok(());
		}
		let levels = retain_levels(crate::compose::resolve_levels(file)?, |n| {
			plan.contains_key(n)
		});
		// Every dependent is a cascade restart here, so no name is a direct target.
		let no_targets = HashSet::new();
		let acted = AtomicBool::new(false);
		self.restart_in_levels(file, &levels, &plan, &no_targets, &acted)
			.await
	}

	/// The running, non-one-off containers of the project, by service.
	async fn running_replicas(&self) -> Result<HashMap<String, Vec<String>>> {
		let mut entries = self.project_container_entries().await?;
		entries.retain(|entry| entry.state == "running" && !is_one_off(entry));
		Ok(group_by_service(entries))
	}
}
