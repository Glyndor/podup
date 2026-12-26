//! File-watch engine for `develop: watch:` rules.
//!
//! [`Engine::watch`] sets up an `inotify`/`kqueue` watcher via `notify`, then
//! dispatches each change event to the matching [`WatchRule`]. Debouncing
//! collapses rapid bursts into a single action. Actions:
//! - `sync`: tar the changed file and upload it into the container; for a
//!   deletion on the host, mirror the removal into the container
//! - `rebuild`: stop container, rebuild image, restart
//! - `restart`: stop and start the container without rebuilding
//! - `sync+restart`: sync first, then restart
//! - `sync+exec`: sync, then run the rule's `exec` command inside the container
//!
//! The per-rule I/O lives in [`actions`]; placement decisions live in
//! [`placement`]; the write-back loop lives in [`writeback`]. The dispatch
//! loop below only owns the watcher plumbing and the per-path decision.

mod actions;
mod filtering;
mod matching;
mod placement;
pub(in crate::backends::engine) mod sync;
#[cfg(feature = "test-helpers")]
mod test_helpers;

use filtering::events;
use filtering::ignore_filter;
use filtering::uploads::Uploads;
use filtering::writeback;

use std::collections::HashMap;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use tokio::sync::mpsc;
use tokio::sync::Notify;
use tracing::{debug, info, warn};

use crate::compose::types::{ComposeFile, WatchAction, WatchRule};
use crate::error::{ComposeError, Result};

use placement::{
	is_dispatch_event, join_container_path, plan_sync_placement, reached_without_links,
	read_only_target_warning, rule_shape, validate_sync_target, RuleShape,
};

use writeback::{effective_mounts_for, writes_back, EffectiveMount};

use crate::engine::Engine;
use crate::ui::progress::{delegate, Stop};

/// Bound on the in-flight watch-event queue (events are dropped when full; a
/// later event re-triggers the sync) and on the paths coalesced into one batch.
/// Together they keep memory bounded under heavy filesystem churn.
const WATCH_CHANNEL_CAP: usize = 1024;
const WATCH_MAX_BATCH_PATHS: usize = 4096;

// ---------------------------------------------------------------------------
// Rule tracking
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct RuleEntry {
	service_name: String,
	container_name: String,
	/// Whether the container runs. A rule whose service has no running replica keeps
	/// its declared names with this false: the change is then made to the replicas
	/// that run when it is acted on.
	running: bool,
	rule: WatchRule,
	abs_path: PathBuf,
	/// Absolute path of the service's local build context, when one exists.
	/// `None` for services without a local `build:` (image-based, or a remote
	/// context like `git://`/`https://`); `Some(...)` is the directory the
	/// `.dockerignore` is loaded from. The watch event's relative path is
	/// stripped against this when the build-context ignore file applies.
	build_context_abs: Option<PathBuf>,
	/// Patterns read once at watch start from the build context's
	/// `.dockerignore` / `.containerignore`. Empty when there is no build
	/// context or when the ignore file is missing. Each pattern is matched
	/// against the path relative to the build context, not to the rule's
	/// `path`, because that is what a `.dockerignore` is written against.
	build_context_patterns: Vec<String>,
	/// The service's effective mounts (bind sources + targets + read-only
	/// flags), shared across every rule of the same service. The per-path
	/// write-back check runs against this vector.
	mounts: Arc<Vec<EffectiveMount>>,
	/// The shape of the rule's path, read when the session starts while the
	/// path still exists. A removal cannot read it from the filesystem (the
	/// entry is gone by then), and a rule whose whole root was deleted with
	/// it would read as a single file.
	shape: RuleShape,
	/// The host paths this rule has uploaded and not yet seen removed. Each
	/// entry has its own record, so replicas of one rule do not share it.
	uploads: Arc<Mutex<Uploads>>,
}

/// The state a watch session carries across its batches: which
/// (container, dest) directories were already ensured with `mkdir -p`, and
/// which (service, pattern) pairs already produced a legacy-pattern
/// warning.
struct WatchState {
	ensured: HashSet<(String, String)>,
	legacy_ignored_warned: HashSet<(String, String)>,
	legacy_included_warned: HashSet<(String, String)>,
	/// The (service, rule path) pairs whose path was skipped because a link
	/// sits on the way to it, each warned about once.
	link_skip_warned: HashSet<(String, String)>,
	/// Whether each action that restarts or recreates a container takes the
	/// project lock itself. False when the caller already holds it.
	lock_per_action: bool,
}

// ---------------------------------------------------------------------------
// Watch target
// ---------------------------------------------------------------------------

/// The path a rule's watcher is registered on, and how it is registered. A
/// single-file rule watches the directory that holds the file: an editor that
/// saves by renaming a new file over it replaces the inode a watch on the
/// file would hold, and the watch would then report nothing more.
fn watch_target(abs_path: &Path, shape: RuleShape) -> (PathBuf, RecursiveMode) {
	match (shape, abs_path.parent()) {
		(RuleShape::File, Some(parent)) => (parent.to_path_buf(), RecursiveMode::NonRecursive),
		_ => (abs_path.to_path_buf(), RecursiveMode::Recursive),
	}
}

/// The watches the rules need, one for each distinct path, in the order the
/// paths first appear. A path that any rule watches recursively is watched
/// recursively: a second watch on a path replaces the first, so a single-file
/// rule in the directory of a directory rule would otherwise leave the
/// subdirectories unwatched.
fn watch_targets<'a>(
	rules: impl IntoIterator<Item = (&'a Path, RuleShape)>,
) -> Vec<(PathBuf, RecursiveMode)> {
	let mut targets: Vec<(PathBuf, RecursiveMode)> = Vec::new();
	for (abs_path, shape) in rules {
		let (target, mode) = watch_target(abs_path, shape);
		match targets.iter_mut().find(|(path, _)| *path == target) {
			Some((_, existing)) => {
				if mode == RecursiveMode::Recursive {
					*existing = mode;
				}
			}
			None => targets.push((target, mode)),
		}
	}
	targets
}

/// The watcher's configuration. Links are reported as links and not followed,
/// so the watcher does not walk into a directory a link points at.
fn watcher_config() -> notify::Config {
	notify::Config::default().with_follow_symlinks(false)
}

/// The symlinked directories inside `root`, each as a path under `root`. The
/// links themselves are read with `symlink_metadata`, so a link to a directory
/// outside the tree is named, not opened.
fn linked_directories(root: &Path) -> Vec<PathBuf> {
	let mut out = Vec::new();
	let Ok(entries) = std::fs::read_dir(root) else {
		return out;
	};
	for entry in entries.flatten() {
		let path = entry.path();
		match std::fs::symlink_metadata(&path) {
			Ok(meta) if meta.file_type().is_symlink() => out.push(path),
			Ok(meta) if meta.is_dir() => out.extend(linked_directories(&path)),
			_ => {}
		}
	}
	out
}

// ---------------------------------------------------------------------------
// Public watch command
// ---------------------------------------------------------------------------

impl Engine {
	/// Set up filesystem watchers from `develop.watch` rules and dispatch sync/rebuild/restart/exec actions on file changes.
	///
	/// **The session's exit status does not reflect the actions it ran.** A sync,
	/// rebuild, restart or exec that fails is warned about and the loop
	/// continues, so this returns `Ok(())` unless pull intent is invalid or the
	/// watchers cannot be set up at all. That matches `docker compose watch`: a
	/// long-running developer loop should survive one failed rebuild rather than
	/// exit. See the exit-status section of `docs/commands.md`.
	pub async fn watch(&self, file: &ComposeFile) -> Result<()> {
		self.watch_session(file, false).await
	}

	/// The standalone `watch` command. It holds no project lock for the whole
	/// session, so each action that restarts or recreates a container takes
	/// the lock itself.
	pub async fn watch_standalone(&self, file: &ComposeFile) -> Result<()> {
		self.watch_session(file, true).await
	}

	/// One watch session. `lock_per_action` is set when the caller does not
	/// hold the project lock.
	async fn watch_session(&self, file: &ComposeFile, lock_per_action: bool) -> Result<()> {
		self.pull_preflight(file)?;
		let mut rule_entries: Vec<RuleEntry> = Vec::new();

		// Pre-compute the effective mounts per service. One `EffectiveMount`
		// vector is enough for every rule of the service; sharing it via `Arc`
		// keeps the per-rule memory down and avoids re-canonicalising the same
		// bind sources per rule.
		let mut service_mounts: HashMap<String, Arc<Vec<EffectiveMount>>> = HashMap::new();
		for name in file.services.keys() {
			service_mounts
				.entry(name.clone())
				.or_insert_with(|| Arc::new(effective_mounts_for(file, name, &self.base_dir)));
		}

		for (name, service) in &file.services {
			if let Some(dev) = &service.develop {
				for rule in &dev.watch {
					validate_sync_target(rule)?;
					// Canonicalise the joined absolute path so the rule's
					// literal `./` does not leak into the warn/info text
					// (`/tmp/d5/./src/f.txt`). The watcher accepts either
					// shape; the printed string is the only thing that needs
					// normalising here. Falls back to the join on canonicalize
					// failure (e.g. a not-yet-existing single-file rule), so
					// the watcher can still set up.
					let joined = self.base_dir.join(&rule.path);
					let abs = std::fs::canonicalize(&joined).unwrap_or(joined);

					// A service with a local `build:` carries a `.dockerignore`
					// the rule should pick up as implicit ignore content, per
					// the Compose Spec. Load it once per rule here so the
					// per-event evaluation is just a pattern match, not a
					// file read on every change.
					let (build_context_abs, build_context_patterns) =
						ignore_filter::local_build_context_patterns(&self.base_dir, service);
					let mounts = service_mounts
						.get(name)
						.cloned()
						.unwrap_or_else(|| Arc::new(Vec::new()));
					// The rule's shape is read here, while the path still
					// exists: a removal dispatched later cannot read it from
					// the filesystem.
					let shape = rule_shape(&abs);
					// One entry per replica: a sync, restart or exec has to reach every
					// container of the service, not only the first one.
					rule_entries.extend(
						self.per_replica(
							RuleEntry {
								running: true,
								service_name: name.clone(),
								container_name: String::new(),
								rule: rule.clone(),
								abs_path: abs,
								build_context_abs,
								build_context_patterns,
								mounts,
								shape,
								uploads: Arc::new(Mutex::new(Uploads::default())),
							},
							service,
						)
						.await,
					);
				}
			}
		}

		if rule_entries.is_empty() {
			return Err(ComposeError::Watch(
				"no develop.watch rules configured".into(),
			));
		}

		// Startup warning: a sync rule whose root would write back through one
		// of the service's bind mounts. The copy itself is dropped per-path by
		// `writes_back` (the file is already shared), but the operator should
		// know up front so a missing copy on a fresh start is not mysterious.
		// The warning is once per rule, not per event.
		for entry in &rule_entries {
			let Some(target) = &entry.rule.target else {
				continue;
			};
			let container_path = join_container_path(&plan_sync_placement(
				&entry.abs_path,
				&entry.abs_path,
				target,
			));
			if let Some(host) = writes_back(&entry.mounts, &container_path, &entry.abs_path) {
				let ending = match entry.rule.action {
					WatchAction::SyncAndRestart => "; the restart still runs",
					WatchAction::SyncAndExec => "; the exec still runs",
					_ => "",
				};
				warn!(
					"{service}: sync target {target} maps back into the watched path ({host}) through a bind mount; \
					 copies that would land there are skipped so they cannot trigger themselves, \
					 and paths under a more specific mount still sync{ending}",
					service = entry.service_name,
					host = host.display(),
				);
			}
		}

		// Each rule is named once, however many replicas it has, with every
		// symlinked directory under its root: the watcher does not report what
		// lies under a link.
		let mut linked_warned: HashSet<(String, String)> = HashSet::new();
		for entry in &rule_entries {
			if !matches!(entry.shape, RuleShape::Directory) {
				continue;
			}
			if !linked_warned.insert((entry.service_name.clone(), entry.rule.path.clone())) {
				continue;
			}
			let root = entry.abs_path.clone();
			let links = match tokio::task::spawn_blocking(move || linked_directories(&root)).await {
				Ok(links) => links,
				Err(e) => {
					warn!(
						"{service}: could not look for links under {root}: {e}",
						service = entry.service_name,
						root = entry.abs_path.display(),
					);
					Vec::new()
				}
			};
			for link in links {
				warn!(
					"{service}: {link} is a link and the watcher does not follow links, so changes under it are not synced",
					service = entry.service_name,
					link = link.display(),
				);
			}
		}

		// The state the session carries across its batches: which
		// (container, dest) directories have been ensured so the best-effort
		// `mkdir -p` exec runs once per target rather than per event, and
		// which (service, pattern) tuples already triggered a legacy
		// warning. The warning is informational, not per-event: a pattern
		// that matches a hundred files across a long session should produce
		// one warning, not a hundred.
		let mut state = WatchState {
			ensured: HashSet::new(),
			legacy_ignored_warned: HashSet::new(),
			legacy_included_warned: HashSet::new(),
			link_skip_warned: HashSet::new(),
			lock_per_action,
		};

		// Warn once per (service, target) when a sync target sits on a
		// `read_only: true` root filesystem with no volume or tmpfs covering it:
		// every sync to it returns `read-only file system`, so the user should
		// learn at startup rather than after the first edit (#1897).
		let mut read_only_warned: HashSet<(String, String)> = HashSet::new();
		for entry in &rule_entries {
			let Some(target) = &entry.rule.target else {
				continue;
			};
			let Some(service) = file.services.get(&entry.service_name) else {
				continue;
			};
			let Some(msg) = read_only_target_warning(&entry.service_name, service, target) else {
				continue;
			};
			if !read_only_warned.insert((entry.service_name.clone(), target.clone())) {
				continue;
			}
			warn!("{msg}");
		}

		// Bounded channel: under heavy filesystem churn an unbounded queue (and the
		// per-batch path accumulation below) can grow without limit. Drop events
		// when the buffer is full: a later event re-triggers the sync, so no state
		// is permanently lost, but memory stays bounded.
		let (tx, mut rx) = mpsc::channel::<notify::Result<notify::Event>>(WATCH_CHANNEL_CAP);
		// The paths the rules watch, for the callback to drop the events of the
		// parent directory of a single-file rule that name no rule.
		let watch_roots: Arc<Vec<(PathBuf, RuleShape)>> = Arc::new(
			rule_entries
				.iter()
				.map(|entry| (entry.abs_path.clone(), entry.shape))
				.collect(),
		);
		// Overflow flag: `events::enqueue` sets this on `TrySendError::Full` so the
		// event loop can spot a dropped event and run a full resync to recover
		// any state (e.g. a deletion) the dropped event carried. The flag is
		// `Arc<AtomicBool>` because the notify callback owns one clone and the
		// watch loop the other; `SeqCst` keeps the "did a drop happen" decision
		// and the loop's `swap(false)` to clear it in a single happens-before.
		let overflow = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
		// Wakeup sidekick for the flag. Without it, the loop can drain the
		// channel, pass both recovery checks, and block in `recv` between an
		// `enqueue` that saw `Full` and the same call's flag store; the flag
		// would then sit set with nothing to wake the loop. `notify_one` keeps
		// a permit when nobody is waiting, so the wakeup cannot be lost.
		let overflow_wake = std::sync::Arc::new(Notify::new());
		let (overflow_cb, overflow_wake_cb) = (overflow.clone(), overflow_wake.clone());
		let mut watcher = RecommendedWatcher::new(
			move |res: events::WatchEvent| {
				if events::touches_rules(&res, &watch_roots) {
					events::enqueue(&tx, &overflow_cb, &overflow_wake_cb, res);
				}
			},
			watcher_config(),
		)
		.map_err(|e| ComposeError::Watch(e.to_string()))?;

		// Register the watcher BEFORE the initial sync runs. A change written
		// between the initial sync and the registration would otherwise never
		// reach the container, because the initial sync's own reads complete
		// before the watcher is listening. This is safe in combination with
		// the upstream filter: `events::enqueue` drops Access events at the
		// callback boundary, so the initial sync's reads never reach the
		// channel and cannot push out real edits (#1984).
		let mut present: Vec<(&Path, RuleShape)> = Vec::new();
		for entry in &rule_entries {
			if entry.abs_path.exists() {
				present.push((&entry.abs_path, entry.shape));
			} else {
				warn!("watch path not found: {}", entry.abs_path.display());
			}
		}
		for (target, mode) in watch_targets(present) {
			watcher
				.watch(&target, mode)
				.map_err(|e| ComposeError::Watch(e.to_string()))?;
		}

		self.sync_all(&rule_entries, &mut state.ensured, "initial sync")
			.await;

		info!("watching {} rule(s); Ctrl+C to stop", rule_entries.len());

		let debounce = Duration::from_millis(100);

		// One claim on Ctrl+C for the whole session, so a signal that arrives
		// while a batch is being dispatched waits here for the next pass.
		let mut interrupt =
			delegate(&[Stop::Interrupt]).map_err(|e| ComposeError::Watch(e.to_string()))?;

		loop {
			// Overflow check has to run before the `recv` so a flag set by an
			// `enqueue` racing this iteration does not sit until the next
			// event; it runs again after dispatch for the same reason.
			self.recover_from_overflow(&overflow, &rule_entries, &mut state.ensured)
				.await;

			let event = tokio::select! {
				ev = rx.recv() => match ev {
					Some(Ok(e)) => e,
					Some(Err(e)) => { warn!("notify error: {e}"); continue; }
					None => break,
				},
				_ = overflow_wake.notified() => continue,
				_ = interrupt.recv() => break,
			};

			// The channel is filtered upstream by `events::enqueue`, so only
			// Create/Modify/Remove events land here. The check below is kept
			// as defence in depth: a future change to the filter would
			// otherwise silently start re-feeding Access events into the
			// dispatch loop and re-open the read-triggered feedback cycle.
			if !is_dispatch_event(&event.kind) {
				continue;
			}

			let mut paths = event.paths;
			let deadline = tokio::time::Instant::now() + debounce;
			// Coalesce events within the debounce window, but stop accumulating once
			// the batch is large so a burst of churn cannot grow `paths` without
			// bound; the remaining events fall into the next batch.
			while paths.len() < WATCH_MAX_BATCH_PATHS {
				match tokio::time::timeout_at(deadline, rx.recv()).await {
					Ok(Some(Ok(e))) => {
						if is_dispatch_event(&e.kind) {
							paths.extend(e.paths);
						}
					}
					_ => break,
				}
			}

			// Collapse paths that notify reported more than once inside the
			// debounce window (e.g. a write and a remove of the same file
			// arriving as a Create and a Remove within 100 ms). The dispatch
			// makes its upload/remove decision per path from the host, so
			// the only thing the second occurrence of a path would do is
			// race the first one; keeping the first-seen order is enough
			// to make that race deterministic.
			let mut seen: HashSet<PathBuf> = HashSet::with_capacity(paths.len());
			paths.retain(|p| seen.insert(p.clone()));

			// A debounce batch may hold many files that map to the same whole-
			// container action; rebuild/restart each container at most once per
			// batch. Sync-type actions stay per-file (each changed file is synced).
			let mut done: HashSet<matching::DoneKey> = HashSet::new();

			self.dispatch_batch(file, &paths, &rule_entries, &mut state, &mut done)
				.await;

			// The recovery check ran before this batch started; an overflow
			// signal that came in while the batch was being dispatched
			// would otherwise wait out the next `recv`. The helper is a
			// no-op when the flag is false.
			self.recover_from_overflow(&overflow, &rule_entries, &mut state.ensured)
				.await;
		}

		Ok(())
	}

	/// Dispatch one debounce batch: every changed path against every rule
	/// that watches it.
	///
	/// A path can be watched by more than one rule: two services may sync
	/// the same directory into their own targets, and one service may
	/// declare two rules over the same path. Every one of them has to run,
	/// so the scan does not stop at the first match; only the whole-container
	/// actions collapse, and only for the rule that would repeat them.
	async fn dispatch_batch(
		&self,
		file: &ComposeFile,
		paths: &[PathBuf],
		rule_entries: &[RuleEntry],
		state: &mut WatchState,
		done: &mut HashSet<matching::DoneKey>,
	) {
		self.refresh_owners(rule_entries).await;
		// The services whose change of this batch was not copied, each named once.
		let mut unsent: HashSet<String> = HashSet::new();
		for path in paths {
			let matched =
				matching::matching_rules(path, rule_entries, done, &mut |entry: &RuleEntry| {
					let mut ctx = ignore_filter::RuleContext {
						rule_abs: &entry.abs_path,
						ctx_abs: entry.build_context_abs.as_deref(),
						base_dir: &self.base_dir,
						service_name: &entry.service_name,
						rule_path: &entry.rule.path,
						ctx_patterns: &entry.build_context_patterns,
						warned: &mut state.legacy_ignored_warned,
					};
					if ignore_filter::ignored_with_fallback(path, &entry.rule.ignore, &mut ctx) {
						return false;
					}
					ctx.warned = &mut state.legacy_included_warned;
					ignore_filter::included_with_fallback(path, &entry.rule.include, &mut ctx)
				});

			for matched_entry in matched {
				// A rule whose service has no running replica acts on the replicas that run
				// when the change is made, and says so when there are none.
				let targets = if matched_entry.running {
					vec![matched_entry.clone()]
				} else {
					self.running_entries(file, matched_entry).await
				};
				if targets.is_empty() {
					// The replicas that ran at the start have their own entries, which act on them.
					let covered = matched_entry
						.uploads
						.lock()
						.is_ok_and(|uploads| uploads.covers_running());
					if !covered && unsent.insert(matched_entry.service_name.clone()) {
						let what = if matches!(matched_entry.rule.action, WatchAction::Sync) {
							"the change was not copied"
						} else {
							"the action was not run"
						};
						warn!(
							"{service}: {what}, because the service has no running replica",
							service = matched_entry.service_name
						);
					}
					continue;
				}
				for entry in &targets {
					if !reached_without_links(&entry.abs_path, path) {
						let rule = (entry.service_name.clone(), entry.rule.path.clone());
						if state.link_skip_warned.insert(rule) {
							warn!(
								"{service}: {path} is reached through a link in the watched path; links are not followed, so changes under it are not synced",
								service = entry.service_name,
								path = path.display()
							);
						}
						continue;
					}
					debug!("dispatch {:?} for {}", entry.rule.action, path.display());

					if let Err(e) = self
						.dispatch_action(
							file,
							path,
							entry,
							&mut state.ensured,
							state.lock_per_action,
						)
						.await
					{
						// Ctrl+C ended the wait for the project lock: the rest of the batch
						// is not run, and the session loop ends on its own interrupt.
						if matches!(e, ComposeError::Interrupted) {
							return;
						}
						warn!("watch action failed: {e}");
					}
				}
			}
		}
	}

	async fn dispatch_action(
		&self,
		file: &ComposeFile,
		path: &Path,
		entry: &RuleEntry,
		ensured: &mut HashSet<(String, String)>,
		per_action_lock: bool,
	) -> Result<()> {
		match &entry.rule.action {
			WatchAction::Sync => {
				self.maybe_sync(entry, path, ensured).await?;
			}
			WatchAction::Rebuild => {
				let _lock = self.action_lock(per_action_lock).await?;
				self.watch_rebuild(file, &entry.service_name).await?;
			}
			WatchAction::Restart => {
				let _lock = self.action_lock(per_action_lock).await?;
				self.watch_restart(
					&entry.container_name,
					self.watch_grace(file, &entry.service_name),
				)
				.await?;
			}
			WatchAction::SyncAndRestart => {
				self.maybe_sync(entry, path, ensured).await?;
				let _lock = self.action_lock(per_action_lock).await?;
				self.watch_restart(
					&entry.container_name,
					self.watch_grace(file, &entry.service_name),
				)
				.await?;
			}
			WatchAction::SyncAndExec => {
				self.maybe_sync(entry, path, ensured).await?;
				if let Some(exec) = &entry.rule.exec {
					self.watch_exec(&entry.container_name, exec.command.clone())
						.await?;
				}
			}
		}
		Ok(())
	}
}

#[cfg(test)]
mod watch_tests;

#[cfg(test)]
mod pull_policy_tests;

#[cfg(all(test, unix))]
mod filter_sync_tests;

#[cfg(all(test, unix))]
mod actions_lock_tests;

#[cfg(all(test, unix))]
mod overflow_tests;

#[cfg(all(test, unix))]
mod covered_tests;

#[cfg(test)]
mod single_file_watch_tests;

#[cfg(test)]
mod watcher_tests;
