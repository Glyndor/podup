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
//! `restart_one_service` that `restart` uses. The hooks share one
//! `restart_deadline` budget per container. The following restart request
//! receives its own full deadline. A `-1` grace leaves both waits uncapped.
//!
//! An optional service's restart failure is a warning. A required failure
//! fails `up` and skips its downstream cascade services, each once.
//! Independent branches still finish; direct `restart` keeps its own policy.
//!
//! The restart is per container. A dependent replica that `up` replaced or
//! created already sees the new dependency; a replica it left as it was still
//! points at the old one, so only those are restarted.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::AtomicBool;

use crate::compose::dependencies::effective_depends_on;
use crate::compose::types::ComposeFile;
use crate::engine::lifecycle::parallel::{join_bounded, restart_service_set, retain_levels};
use crate::engine::lifecycle::scale::is_one_off;
use crate::engine::Engine;
use crate::error::Result;

/// What `up` did to one service, as far as the cascade reads it: whether the removal
/// of one of its containers was issued in this run. That makes the service a cause
/// for its dependents. Recorded when the removal is issued (see `Recorder` in
/// `up_one.rs`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ServiceOutcome {
	/// A removal of an existing container of this service was issued in this run.
	pub(crate) replaced: bool,
}

/// The containers `up` restarts once its dependencies are up again.
///
/// The rule, as the cascade applies it:
/// - A cause is a service whose container this run replaced: the removal of one of
///   its containers was issued, and that fact is recorded when the DELETE is issued
///   (see `Recorder` in `up_one.rs`). Causes are not derived from listings: a
///   scale-down is not a cause, and a DELETE that then fails still costs one
///   unneeded restart. The cascade reaches one level only.
/// - A candidate is a live replica of a dependent of a cause (a service that
///   declares `restart: true` on it) whose container id is in the project's first
///   listing, taken before this run touched anything. A live replica whose id is
///   not in that listing was created by this run, and is never restarted.
/// - Nothing else decides: not the names, and not whether a removal or a create was
///   answered, refused or cancelled. What counts is what is live afterwards, and
///   whether it existed before.
/// - A replica is restarted at most once per run.
///
/// `running` holds the running, non-one-off containers of each service with their
/// names and ids, listed after the start pass. `no_deps` disables the cascade, as
/// `restart --no-deps` does, and a service outside `enabled` is left alone.
pub(crate) fn dependents_to_restart(
	file: &ComposeFile,
	actions: &HashMap<String, ServiceOutcome>,
	enabled: &HashSet<String>,
	running: &HashMap<String, Vec<(String, String)>>,
	first_ids: &HashSet<String>,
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
		let names: Vec<String> = live
			.iter()
			.filter(|(_, id)| first_ids.contains(id))
			.map(|(container, _)| container.clone())
			.collect();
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
	// The per-run state is passed as separate values; a struct would only rename the list.
	pub(crate) async fn restart_replaced_dependents(
		&self,
		file: &ComposeFile,
		actions: &HashMap<String, ServiceOutcome>,
		enabled: &HashSet<String>,
		no_deps: bool,
		explicit_targets: &[String],
		first_ids: &HashSet<String>,
	) -> Result<()> {
		// A dry run sends nothing, so it has nothing to restart.
		if self.client.is_dry_run() || !actions.values().any(|outcome| outcome.replaced) {
			return Ok(());
		}
		let running = self.running_replicas().await?;
		let plan = dependents_to_restart(file, actions, enabled, &running, first_ids, no_deps);
		if plan.is_empty() {
			return Ok(());
		}
		let levels = retain_levels(crate::compose::resolve_levels(file)?, |n| {
			plan.contains_key(n)
		});
		let acted = AtomicBool::new(false);
		self.restart_up_in_levels(file, &levels, &plan, enabled, &acted, explicit_targets)
			.await
	}

	/// The cascade of `up`, level by level. An optional service's failure is a
	/// warning; a required one fails `up` and skips the services that depend on
	/// it, transitively, each once. Every level is awaited, and the first required
	/// error in level order wins.
	async fn restart_up_in_levels(
		&self,
		file: &ComposeFile,
		levels: &[Vec<String>],
		plan: &HashMap<String, Vec<String>>,
		enabled: &HashSet<String>,
		acted: &AtomicBool,
		explicit_targets: &[String],
	) -> Result<()> {
		let in_scope: Vec<&str> = file
			.services
			.keys()
			.filter(|name| enabled.contains(*name))
			.map(String::as_str)
			.collect();
		let tolerated: HashSet<&str> = in_scope
			.iter()
			.copied()
			.filter(|name| {
				// A service the user named on the command line is never optional: a
				// failed restart of it fails `up`, as a failed start of it does.
				!explicit_targets
					.iter()
					.any(|target| target.as_str() == *name)
					&& super::schedule::optional_for_every_dependent(name, &in_scope, file)
			})
			.collect();
		let mut blocked = HashSet::new();
		let mut first_err = None;
		for level in levels {
			let mut pending = Vec::new();
			for name in level {
				if blocked.contains(name) {
					tracing::warn!("service {name} skipped: a required dependency did not restart");
					if let Some(containers) = plan.get(name) {
						for container in containers {
							crate::ui::progress_line("Container", container, "Skipped");
						}
					}
				} else {
					pending.push(name);
				}
			}
			let results = join_bounded(pending.into_iter().map(|name| async move {
				let service = &file.services[name];
				let names = plan.get(name).cloned().unwrap_or_default();
				let result = self
					.restart_one_service(
						names,
						self.grace_period_secs(service),
						&service.pre_stop,
						"Restarted (dependency)",
						acted,
					)
					.await;
				(name, result)
			}))
			.await;
			for (name, result) in results {
				if let Err(e) = result {
					if tolerated.contains(name.as_str()) {
						tracing::warn!("optional service {name} did not restart: {e}");
					} else {
						block_downstream(file, name, &mut blocked);
						first_err.get_or_insert(e);
					}
				}
			}
		}
		first_err.map_or(Ok(()), Err)
	}

	/// The running, non-one-off containers of the project, by service, each with its
	/// name and its id.
	async fn running_replicas(&self) -> Result<HashMap<String, Vec<(String, String)>>> {
		let mut entries = self.project_container_entries().await?;
		entries.retain(|entry| entry.state == "running" && !is_one_off(entry));
		let mut by_service: HashMap<String, Vec<(String, String)>> = HashMap::new();
		for entry in entries {
			let (Some(service), Some(raw)) =
				(entry.labels.get("podup.service"), entry.names.first())
			else {
				continue;
			};
			by_service
				.entry(service.clone())
				.or_default()
				.push((raw.trim_start_matches('/').to_string(), entry.id.clone()));
		}
		Ok(by_service)
	}
}

/// Marks every service that depends on `failed`, transitively, as blocked. Every
/// effective dependency edge counts, not only the `restart: true` ones, so an
/// intermediate that is not in the plan cannot hide a downstream service.
fn block_downstream(file: &ComposeFile, failed: &str, blocked: &mut HashSet<String>) {
	let mut pending = vec![failed.to_string()];
	while let Some(dependency) = pending.pop() {
		for (name, service) in &file.services {
			let deps = effective_depends_on(service, &file.services);
			if deps.service_names().contains(&dependency) && blocked.insert(name.clone()) {
				pending.push(name.clone());
			}
		}
	}
}
