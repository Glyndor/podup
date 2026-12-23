//! Per-service start scheduling for `up`/`create`.
//!
//! Split from `lifecycle/mod.rs` to keep that file within the source line limit. The
//! scheduler is a subject of its own: it is where the difference between
//! "levels" and "a dependency graph" lives, and the two deadlock hazards it
//! avoids are documented inline rather than being folded into `run_up`.

use std::collections::{HashMap, HashSet};

use crate::compose::dependencies::effective_depends_on;
use crate::compose::types::ComposeFile;
use crate::error::Result;

use crate::engine::lifecycle::up::readiness::SharedReady;
use crate::engine::lifecycle::up::restart_dependents::ServiceOutcome;
use crate::engine::lifecycle::{Engine, ExistingContainer};

impl Engine {
	/// Start every scheduled service, each as soon as its own dependencies are
	/// up. `levels` is used only for its membership and validation, not as a
	/// barrier.
	// The per-run state is passed as separate values from its one caller; a struct would only rename the list.
	#[allow(clippy::too_many_arguments)]
	pub(in crate::backends::engine::lifecycle) async fn start_services_by_dependency(
		&self,
		levels: &[Vec<String>],
		file: &ComposeFile,
		enabled: &HashSet<String>,
		target_set: &Option<HashSet<String>>,
		explicit_targets: &[String],
		existing: &HashMap<String, ExistingContainer>,
		no_recreate: bool,
		force_recreate: bool,
		start: bool,
		readiness: &HashMap<String, SharedReady<'_>>,
	) -> Result<HashMap<String, ServiceOutcome>> {
		// Per-service scheduling, not level barriers. A service starts as soon
		// as *its own* dependencies are up, rather than waiting for every
		// service in the level ahead of it.
		//
		// The levels are still resolved, because that is what validates the
		// graph (a cycle or a missing required dependency is an error before
		// anything is created); they just no longer gate execution.
		//
		// Measured cost of the barrier on a 41-service level with one dependent
		// behind one of them: the dependent started 809ms after its dependency
		// under barriers and 129ms under docker compose's per-service DAG,
		// because a level is created with bounded concurrency and the barrier
		// made the dependent wait for the last batch rather than for what it
		// actually needed.
		//
		// Two things make this safe to do with plain futures:
		//
		// * `try_join_all` polls *every* future, so a service blocked on a
		//   dependency yields and the others make progress. `buffer_unordered`
		//   would deadlock here: it only polls the first N, and those N can
		//   all be waiting on a dependency that is queued behind them.
		// * the concurrency bound is a semaphore held only across the actual
		//   work, never across a dependency wait, for the same reason.
		//
		// A failure cancels the rest: `try_join_all` drops the other futures on
		// the first error, so a service still waiting on a dependency that will
		// now never come up is dropped rather than hanging.
		let scheduled: Vec<&str> = levels
			.iter()
			.flatten()
			.filter(|name| enabled.contains(*name))
			.filter(|name| target_set.as_ref().is_none_or(|set| set.contains(*name)))
			.map(String::as_str)
			.collect();
		let permits = std::sync::Arc::new(tokio::sync::Semaphore::new(
			crate::engine::lifecycle::parallel::MAX_LIFECYCLE_CONCURRENCY,
		));
		// `None` while the service is still starting, `Some(true)` once it is up
		// and `Some(false)` when it failed and `up` carries on without it.
		let done: std::collections::HashMap<&str, tokio::sync::watch::Sender<Option<bool>>> =
			scheduled
				.iter()
				.map(|name| (*name, tokio::sync::watch::channel(None).0))
				.collect();
		// A service whose failure does not stop `up`: something in this run
		// depends on it and every such dependent declares it `required: false`.
		// A failure anywhere else still cancels the run, as before.
		let tolerated: HashSet<&str> = scheduled
			.iter()
			.copied()
			.filter(|name| {
				!explicit_targets
					.iter()
					.any(|target| target.as_str() == *name)
					&& optional_for_every_dependent(name, &scheduled, file)
			})
			.collect();
		let tolerated = &tolerated;

		// Borrow the shared inputs once so the closure captures references
		// rather than trying to move them per service.
		let enabled = &enabled;
		let target_set = &target_set;
		let existing = &existing;
		let readiness = &readiness;
		let started = scheduled.iter().map(|name| {
			let permits = permits.clone();
			let done = &done;
			// Only the dependencies this service actually declares, and only
			// those that are in this run's scheduled set; a service excluded by
			// profiles or an explicit target list is not going to signal.
			let deps: Vec<tokio::sync::watch::Receiver<Option<bool>>> = file
				.services
				.get(*name)
				.map(|s| effective_depends_on(s, &file.services).service_names())
				.unwrap_or_default()
				.into_iter()
				.filter_map(|d| done.get(d.as_str()).map(|tx| tx.subscribe()))
				.collect();
			async move {
				for mut rx in deps {
					// `changed()` errors only when every sender is gone, which
					// here means the run is being torn down; treat it as done and
					// let `try_join_all` surface the real error.
					while rx.borrow_and_update().is_none() {
						if rx.changed().await.is_err() {
							break;
						}
					}
				}
				// The permit is taken *after* the waits, so a blocked service
				// never occupies one.
				let _permit = permits.acquire().await;
				let result = self
					.up_one_service(
						name,
						file,
						enabled,
						target_set,
						existing,
						no_recreate,
						self.recreate_forced(name, explicit_targets, force_recreate),
						start,
						readiness,
					)
					.await;
				match result {
					Ok(action) => {
						if let Some(tx) = done.get(*name) {
							let _ = tx.send(Some(true));
						}
						Ok((name.to_string(), action))
					}
					// Every dependent of this service declared it optional, so
					// its failure is a warning and the dependents are released.
					Err(_) if tolerated.contains(*name) => {
						tracing::warn!("an optional service did not start");
						crate::ui::progress_line("Container", name, "Failed");
						if let Some(tx) = done.get(*name) {
							let _ = tx.send(Some(false));
						}
						Ok((name.to_string(), ServiceOutcome::default()))
					}
					Err(e) => Err(e),
				}
			}
		});
		let actions = futures_util::future::try_join_all(started).await?;
		Ok(actions.into_iter().collect())
	}
}

impl Engine {
	/// Whether `name` is replaced even when unchanged: with `--force-recreate`
	/// every service is, and with `--always-recreate-deps` the ones that were
	/// not named on the command line. With no service named they are all
	/// selected, so there is no dependency left to single out.
	pub(in crate::backends::engine::lifecycle) fn recreate_forced(
		&self,
		name: &str,
		explicit_targets: &[String],
		force_recreate: bool,
	) -> bool {
		force_recreate
			|| (self.always_recreate_deps
				&& !explicit_targets.is_empty()
				&& !explicit_targets.iter().any(|target| target == name))
	}
}

/// Whether `name` has at least one dependent among the `scheduled` services
/// and every one of them declares it `required: false`.
fn optional_for_every_dependent(name: &str, scheduled: &[&str], file: &ComposeFile) -> bool {
	let mut has_dependent = false;
	for other in scheduled {
		let Some(service) = file.services.get(*other) else {
			continue;
		};
		let depends_on = effective_depends_on(service, &file.services);
		if depends_on.service_names().iter().any(|d| d == name) {
			has_dependent = true;
			if depends_on.required_for(name) {
				return false;
			}
		}
	}
	has_dependent
}
