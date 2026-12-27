//! Watch-event filter and per-path dispatch decision (#1984).
//!
//! [`should_enqueue`] keeps only events that drive a sync, plus errors, so
//! inotify's `Access(Open)` for every file the initial sync reads never takes
//! a slot in the bounded channel. [`enqueue`] records an overflow when the
//! channel is full, so the loop can resync. [`sync_op_for`] decides upload or
//! removal for each path from the host, not from the kind of the first event
//! in a debounce batch.
//! `Engine::sync_all` runs the initial sync, and the full resync after an
//! overflow.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use tokio::sync::mpsc;
use tokio::sync::Notify;
use tracing::debug;

use crate::backends::engine::host_files::watch::filtering::ignore_filter::RuleFilter;
use crate::backends::engine::host_files::watch::filtering::replicas::{
	running_replica_entries, running_replicas_in, template_covers_running,
};
use crate::backends::engine::host_files::watch::filtering::uploads::Uploads;
use crate::backends::engine::host_files::watch::filtering::writeback::removal_guard;
use crate::backends::engine::host_files::watch::placement::{
	is_dispatch_event, plan_remove_placement, RuleShape,
};
use crate::backends::engine::host_files::watch::RuleEntry;
use crate::compose::types::{ComposeFile, WatchAction};
use crate::engine::Engine;
use tracing::{info, warn};

/// The mpsc item produced by the notify callback, after the
/// [`should_enqueue`] filter has run. Matches the notify crate's own
/// [`notify::Result`]; the watch loop just unwraps the same shape.
pub(in crate::backends::engine::host_files::watch) type WatchEvent = notify::Result<notify::Event>;

/// The containers of the project as one listing, or `None` when the listing
/// failed.
pub(in crate::backends::engine::host_files::watch) type ProjectListing =
	Option<Vec<crate::libpod::types::container::ContainerListEntry>>;

/// The `label` of the initial sync that a session runs at its start. A rule of
/// that sync which reaches no container is named once for its service.
pub(in crate::backends::engine::host_files::watch) const INITIAL_SYNC: &str = "initial sync";

/// True when `res` should occupy a slot in the watch channel.
///
/// Errors must reach the loop so it can `warn!` on them; the rest of the
/// keep set is exactly what `is_dispatch_event` would let through
/// downstream, plus a `Rescan` event (the inotify queue overflow signal):
/// that one has no path the host cares about and the loop's
/// `is_dispatch_event` check would otherwise discard it before the loop
/// wakes up, so the recovery path would never know the kernel itself
/// declared an overflow. The flag and the channel both carry it; the
/// loop's filter still drops it after the recovery runs.
pub(in crate::backends::engine::host_files::watch) fn should_enqueue(res: &WatchEvent) -> bool {
	match res {
		Err(_) => true,
		Ok(e) => e.need_rescan() || is_dispatch_event(&e.kind),
	}
}

/// True when `res` concerns a rule: an error, a rescan, or an event on a path
/// a rule watches, which is anything under a directory rule and the file
/// itself for a single-file rule. The parent of a single-file rule is watched
/// whole, so its other entries are dropped here, before they take a slot in
/// the queue.
pub(in crate::backends::engine::host_files::watch) fn touches_rules(
	res: &WatchEvent,
	roots: &[(std::path::PathBuf, RuleShape)],
) -> bool {
	let Ok(event) = res else {
		return true;
	};
	if event.need_rescan() || event.paths.is_empty() {
		return true;
	}
	event.paths.iter().any(|path| {
		roots.iter().any(|(root, shape)| match shape {
			RuleShape::Directory => path.starts_with(root),
			RuleShape::File => path == root,
		})
	})
}

/// Push `res` into the watch channel, or record an overflow.
///
/// A `Rescan` event (the inotify queue overflow signal) sets the flag
/// before any `try_send`: that path has nothing to deliver to the loop's
/// dispatch logic, but the loop still has to see the kernel's "you missed
/// something" so the recovery path runs. Sending it on is best-effort:
/// the loop's `is_dispatch_event` filter drops it again after the
/// recovery has had a chance to look at the flag.
///
/// On `TrySendError::Full` the overflow flag is set so the loop resyncs
/// on its next iteration, and the existing `debug!` line keeps the drop
/// observable to operators. `Closed` is the normal "the consumer went
/// away" path and gets only the same `debug!` line.
///
/// Every time the flag is set (the `Rescan` case and the `Full` case)
/// `overflow_wake.notify_one()` is called as well. `notify_one` retains a
/// permit when nobody is waiting at the moment of the call, so the wakeup
/// cannot be lost to the race where the consumer drains the channel and
/// blocks in `recv` between the channel rejecting the event and the
/// callback storing the flag.
pub(in crate::backends::engine::host_files::watch) fn enqueue(
	tx: &mpsc::Sender<WatchEvent>,
	overflow: &std::sync::atomic::AtomicBool,
	overflow_wake: &Notify,
	res: WatchEvent,
) {
	let needs_rescan = match &res {
		Ok(e) => e.need_rescan(),
		Err(_) => false,
	};
	if !should_enqueue(&res) {
		return;
	}
	if needs_rescan {
		overflow.store(true, std::sync::atomic::Ordering::SeqCst);
		overflow_wake.notify_one();
	}
	match tx.try_send(res) {
		Ok(()) => {}
		Err(mpsc::error::TrySendError::Full(res)) => {
			overflow.store(true, std::sync::atomic::Ordering::SeqCst);
			overflow_wake.notify_one();
			debug!("watch event dropped (channel full): {res:?}");
		}
		Err(mpsc::error::TrySendError::Closed(res)) => {
			debug!("watch event dropped (channel closed): {res:?}");
		}
	}
}

/// What to do with a single host path in a dispatch batch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::backends::engine::host_files::watch) enum SyncOp {
	/// The path is present on the host: tar it and PUT it into the container.
	Upload,
	/// The path is gone on the host: mirror the deletion into the container.
	Remove,
}

/// Upload when the path exists on the host, remove when it does not.
///
/// `symlink_metadata` does not follow links, so a dangling symlink counts as
/// present and is uploaded as a link, the same rule the initial sync applies.
/// A `NotFound` or `NotADirectory` error means the host path is absent (the
/// file was deleted, or the rule's root is a file and the changed entry is
/// under it), so a `Remove` is the right call. Any other error (a permission
/// error, an EIO on a network mount, a stale handle) is propagated to the
/// caller: the path on disk is unknown, and removing the container copy
/// because the host was briefly unreadable is exactly the bug this function
/// exists to prevent.
pub(in crate::backends::engine::host_files::watch) fn sync_op_for(
	path: &Path,
) -> std::io::Result<SyncOp> {
	match std::fs::symlink_metadata(path) {
		Ok(_) => Ok(SyncOp::Upload),
		Err(e) => match e.kind() {
			std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory => Ok(SyncOp::Remove),
			_ => Err(e),
		},
	}
}

/// Forget the refused removals whose host path exists again. A recovery uploads
/// every path it finds on the host, so a refusal of such a path no longer holds:
/// a later deletion must be removed from the container. A path that cannot be
/// checked keeps its refusal.
fn forget_refusals_of_present_paths(rule_entries: &[RuleEntry]) {
	for entry in rule_entries {
		let refused: Vec<(String, PathBuf)> = match entry.refused_removals.lock() {
			Ok(set) => set.iter().cloned().collect(),
			Err(_) => continue,
		};
		let present: Vec<(String, PathBuf)> = refused
			.into_iter()
			.filter(|(_, path)| matches!(sync_op_for(path), Ok(SyncOp::Upload)))
			.collect();
		if let Ok(mut set) = entry.refused_removals.lock() {
			for key in &present {
				set.remove(key);
			}
		}
	}
}

impl Engine {
	/// Run the per-rule sync loop. Used both at startup and on an
	/// overflow-driven resync; both paths run only the rules with
	/// `initial_sync: true`, because that flag is the user's contract
	/// for "this rule accepts a full upload". A rule without
	/// `initial_sync` filters what it accepts through its `ignore` /
	/// `include` lists; a recovery-driven full upload would ignore those
	/// filters and could write a file the rule was configured to
	/// exclude. A rule whose root would write back through a bind mount
	/// (so the upload would copy the tree onto itself) is skipped here
	/// as well and added to the failed list, so the recovery summary can
	/// still name it; the per-path dispatch handles later changes for
	/// carve-out subtrees that do not write back. `label` is what the
	/// `info!` / `warn!` lines print (`"initial sync"` at startup,
	/// `"resync"` from the overflow recovery).
	///
	/// Returns the `service:path` of every rule that the sync step
	/// tried to cover but could not (root missing or unreadable, the
	/// root writes back, or the upload itself returned an error). The
	/// startup path ignores the return value: its behaviour is
	/// unchanged. The overflow-recovery path appends these to its
	/// not-recovered list so the summary can tell the operator which
	/// rules were skipped silently by the earlier implementation.
	pub(in crate::backends::engine::host_files::watch) async fn sync_all_with(
		&self,
		rule_entries: &[RuleEntry],
		ensured: &mut HashSet<(String, String)>,
		label: &str,
		listing: &ProjectListing,
	) -> Vec<String> {
		let mut failed: Vec<String> = Vec::new();
		let mut unreached: HashSet<String> = HashSet::new();
		for template in rule_entries {
			if !template.rule.initial_sync {
				continue;
			}
			let id = format!("{}:{}", template.service_name, template.rule.path);
			// A missing watch path cannot be synced: the watcher-setup
			// loop above will warn about it, so skip both the
			// `initial sync` log and the (doomed) sync itself.
			// `symlink_metadata` is used (not `exists`) so a path that
			// exists only as a dangling symlink is still synced: the
			// packer in `watch/sync.rs` preserves links, and the rule's
			// intent there is to upload the link itself.
			if std::fs::symlink_metadata(&template.abs_path).is_err() {
				failed.push(id);
				continue;
			}
			// A rule whose service has no running replica is synced to the replicas
			// that run now; with none, nothing is copied and the rule is named.
			let targets = if template.running {
				vec![template.clone()]
			} else {
				running_replica_entries(template, listing)
			};
			// Without a listing the replicas are unknown: the rule is named as failed,
			// and the start does not claim that no container was reached.
			if targets.is_empty()
				&& listing.is_none()
				&& !template.running
				&& !template_covers_running(template)
			{
				failed.push(id);
				continue;
			}
			// Nothing is copied for a service with no running replica. The start names it
			// once, unless its own replicas are covered by other entries.
			if targets.is_empty()
				&& label == INITIAL_SYNC
				&& !template_covers_running(template)
				&& unreached.insert(template.service_name.clone())
			{
				warn!(
					"{service}: no replica is running, so the initial sync reached no container; only changes made while one runs are synced",
					service = template.service_name
				);
			}
			// A placeholder that leaves out the replicas running at the start is covered by
			// their own entries, which name a failure themselves.
			let mut covered = !targets.is_empty() || template_covers_running(template);
			for entry in &targets {
				let Some(target) = &entry.rule.target else {
					continue;
				};
				info!("{label} {} -> {target}", entry.abs_path.display());
				match self
					.sync_to_container_with_refusals(
						&entry.container_name,
						&entry.abs_path,
						&entry.abs_path,
						target,
						ensured,
						&entry.mounts,
						&entry.abs_path,
						Some(&RuleFilter::for_rule(entry, &self.base_dir)),
						&entry.uploads,
						Some(entry.refused_removals.as_ref()),
					)
					.await
				{
					Ok(()) => {}
					Err(e) => {
						warn!("{label} failed: {e}");
						covered = false;
					}
				}
			}
			if !covered {
				failed.push(id);
			}
		}
		failed
	}

	/// [`Self::sync_all_with`] with a listing of its own, for the tests.
	#[cfg(all(test, unix))]
	pub(in crate::backends::engine::host_files::watch) async fn sync_all(
		&self,
		rule_entries: &[RuleEntry],
		ensured: &mut HashSet<(String, String)>,
		label: &str,
	) -> Vec<String> {
		let listing = self.project_listing().await;
		self.sync_all_with(rule_entries, ensured, label, &listing)
			.await
	}

	/// Remember what one upload of `path` put into the container: `path` itself
	/// and, when it is a directory, the entries under it, each one only when the
	/// rule's ignore and include lists let it through.
	///
	/// The walk runs on a blocking thread: it reads the whole subtree of a
	/// synced directory, and doing that on a runtime worker would stall the
	/// The rules the overflow path could not cover. A plain `sync` rule
	/// with `initial_sync` IS covered (the resync uploads it whole),
	/// unless `sync_all` could not copy it, in which case the entry passed
	/// in `failed` is appended: a failed upload, a missing root, or a service
	/// with no running replica. Anything else (a sync rule without
	/// `initial_sync`, any `sync+restart` / `sync+exec` rule whose
	/// restart or exec was not re-run, any `rebuild` / `restart` rule)
	/// is named once in the warning.
	pub(in crate::backends::engine::host_files::watch) fn rules_not_recovered(
		rule_entries: &[RuleEntry],
		failed: &[String],
	) -> Vec<String> {
		let mut out: Vec<String> = Vec::new();
		for id in failed {
			if !out.contains(id) {
				out.push(id.clone());
			}
		}
		for entry in rule_entries {
			if entry.rule.initial_sync && matches!(entry.rule.action, WatchAction::Sync) {
				continue;
			}
			let id = format!("{}:{}", entry.service_name, entry.rule.path);
			if !out.contains(&id) {
				out.push(id);
			}
		}
		out
	}

	/// When the watch channel has signalled an overflow (either the
	/// bounded queue dropped an event or notify itself reported
	/// `IN_Q_OVERFLOW` as a `Rescan` event), re-run the same sync the
	/// initial startup ran, name the rules that the recovery could not
	/// cover, and clear the flag. Called from the loop at the top of the
	/// iteration and again after a batch has been dispatched, so a
	/// queue overflow that surfaced while a batch was being processed
	/// still gets the recovery before the next batch. The recovery also removes
	/// from the container the files the rules uploaded that the host no longer
	/// has, since the events that reported those deletions may have been dropped.
	pub(in crate::backends::engine::host_files::watch) async fn recover_from_overflow(
		&self,
		overflow: &std::sync::atomic::AtomicBool,
		rule_entries: &[RuleEntry],
		ensured: &mut HashSet<(String, String)>,
	) {
		if !overflow.swap(false, std::sync::atomic::Ordering::SeqCst) {
			return;
		}
		forget_refusals_of_present_paths(rule_entries);
		let listing = self.refresh_owners(rule_entries).await;
		let failed = self
			.sync_all_with(rule_entries, ensured, "resync", &listing)
			.await;
		self.mirror_removals(rule_entries, ensured).await;
		let unrecovered = Self::rules_not_recovered(rule_entries, &failed);
		if unrecovered.is_empty() {
			warn!("watch event queue overflowed; resynced every rule");
		} else {
			warn!(
				"watch event queue overflowed; resynced the rules with initial_sync, but changes for {list} may not have been applied; save those files again to apply them",
				list = unrecovered.join(", ")
			);
		}
		let truncated = Self::rules_with_truncated_record(rule_entries);
		if !truncated.is_empty() {
			warn!(
				"watch event queue overflowed; some uploads for {list} were not remembered, so deletions there may be missing from the container",
				list = truncated.join(", ")
			);
		}
	}

	/// Remove from the container the remembered entries the host no longer has:
	/// the deletions whose events the overflow dropped, and the files packed and
	/// deleted between two walks. Each container is sent only the removals of
	/// what it received. The removals go in batches, one `rm` for many paths, and
	/// a failed batch is tried path by path. A path that came back on the host
	/// stays. A removal that fails stays remembered, so the next overflow tries it.
	async fn mirror_removals(
		&self,
		rule_entries: &[RuleEntry],
		ensured: &mut HashSet<(String, String)>,
	) {
		for entry in rule_entries {
			let Some(target) = &entry.rule.target else {
				continue;
			};
			for (container, uploads) in self.record_holders(entry).await {
				let snapshot = match uploads.lock() {
					Ok(uploads) => uploads.snapshot(),
					Err(_) => continue,
				};
				let gone: Vec<PathBuf> = snapshot
					.into_iter()
					.filter(|path| matches!(sync_op_for(path), Ok(SyncOp::Remove)))
					.collect();
				if matches!(entry.shape, RuleShape::File) {
					for path in &gone {
						let removed = self
							.dispatch_sync(
								&container,
								&entry.abs_path,
								path,
								target,
								ensured,
								&entry.mounts,
								&entry.abs_path,
								entry.shape,
								Ok(SyncOp::Remove),
								None,
								&entry.uploads,
							)
							.await;
						match removed {
							Ok(()) => forget(&uploads, path),
							Err(e) => warn!("resync: {e}"),
						}
					}
					continue;
				}
				let mut batch: Vec<(PathBuf, String)> = Vec::new();
				let mut bytes = 0;
				// The last removal accepted by the guard: the paths under it go with it.
				// A refused path does not cover the paths under it, which are tried alone.
				let mut accepted: Option<PathBuf> = None;
				for path in &gone {
					if accepted.as_ref().is_some_and(|root| path.starts_with(root)) {
						continue;
					}
					// A removal the container refused is not tried again until an event names the path.
					let refused = (container.clone(), path.clone());
					if entry
						.refused_removals
						.lock()
						.is_ok_and(|set| set.contains(&refused))
					{
						continue;
					}
					let placement =
						plan_remove_placement(entry.shape, &entry.abs_path, path, target);
					let container_path = match removal_guard(
						&placement,
						entry.shape,
						&entry.mounts,
						&entry.abs_path,
					) {
						Ok(Some(container_path)) => {
							accepted = Some(path.clone());
							container_path
						}
						Ok(None) => {
							forget(&uploads, path);
							continue;
						}
						Err(e) => {
							// Refused for good (a mount point, for one): warned about once,
							// then forgotten so the next resync does not repeat it.
							warn!("resync: {e}");
							forget_exact(&uploads, path);
							continue;
						}
					};
					if !batch.is_empty()
						&& (batch.len() >= RM_BATCH_PATHS
							|| bytes + container_path.len() > RM_BATCH_BYTES)
					{
						self.flush_removals(
							&container,
							&uploads,
							&entry.refused_removals,
							std::mem::take(&mut batch),
						)
						.await;
						bytes = 0;
					}
					bytes += container_path.len();
					batch.push((path.clone(), container_path));
				}
				self.flush_removals(&container, &uploads, &entry.refused_removals, batch)
					.await;
			}
		}
	}

	/// Give each running entry the record of the container that has its name now.
	/// A record belongs to one container id: when the replica was recreated under
	/// the same name, or the record has no known owner, the entry's record is
	/// emptied and owned by the new id, so nothing is ever removed from a container
	/// for a file it did not receive. One listing of the project per call; a container that is
	/// not running keeps the record it had, and a failed listing changes nothing.
	pub(in crate::backends::engine::host_files::watch) async fn refresh_owners(
		&self,
		rule_entries: &[RuleEntry],
	) -> ProjectListing {
		let listing = self.project_listing().await;
		for entry in rule_entries.iter().filter(|entry| entry.running) {
			let Some(live) = running_replicas_in(&listing, &entry.service_name) else {
				continue;
			};
			let Some((_, id)) = live.iter().find(|(name, _)| name == &entry.container_name) else {
				continue;
			};
			if let Ok(mut uploads) = entry.uploads.lock() {
				if uploads.container_id() != id.as_str() {
					*uploads = Uploads::of_container(id);
				}
			}
		}
		listing
	}

	/// The containers of the project, read with one listing. `None` when the
	/// listing fails.
	pub(in crate::backends::engine::host_files::watch) async fn project_listing(
		&self,
	) -> ProjectListing {
		match self.project_container_entries().await {
			Ok(entries) => Some(entries),
			Err(e) => {
				debug!("watch: listing the containers of the project failed: {e}");
				None
			}
		}
	}

	/// The running replicas of `service_name` as (container name, container id),
	/// in replica order, from a fresh listing. `None` when the listing fails.
	pub(in crate::backends::engine::host_files::watch) async fn live_replica_ids(
		&self,
		service_name: &str,
	) -> Option<Vec<(String, String)>> {
		let listing = self.project_listing().await;
		running_replicas_in(&listing, service_name)
	}

	/// The entries a rule of a service with no running replica acts on, as the
	/// project lists the running replicas in `listing` when the change is made: one
	/// entry for each, in replica order. Each entry carries the session's upload
	/// record for its container, found by the container id, so what it uploads is
	/// remembered for the session. A replica that was replaced has a new id and
	/// starts with an empty record. Empty when none runs, and when the listing
	/// failed.
	pub(in crate::backends::engine::host_files::watch) fn running_entries(
		&self,
		file: &ComposeFile,
		entry: &RuleEntry,
		listing: &ProjectListing,
	) -> Vec<RuleEntry> {
		if file.services.get(&entry.service_name).is_none() {
			return Vec::new();
		}
		running_replica_entries(entry, listing)
	}

	/// The containers a rule's remembered uploads may sit in, each with the record
	/// of what it received there. A running entry is its one container, unless
	/// that container is no longer running or was replaced by another id, since
	/// its record belongs to the id it was made for (a record with no known id
	/// matches by name). A rule that had no running replica at
	/// the start is looked up by container id among the replicas that run now, and
	/// only those with a record are returned: a replaced replica has a new id and
	/// gets nothing it never received. A failed listing returns nothing for such a
	/// rule and the entry itself for a running one.
	async fn record_holders(&self, entry: &RuleEntry) -> Vec<(String, Arc<Mutex<Uploads>>)> {
		let live = self.live_replica_ids(&entry.service_name).await;
		if entry.running {
			let Some(live) = live else {
				return vec![(entry.container_name.clone(), Arc::clone(&entry.uploads))];
			};
			// The record belongs to the container it was made for: a replica recreated
			// under the same name has another id and never received what it holds.
			let owner = entry
				.uploads
				.lock()
				.map(|uploads| uploads.container_id().to_string())
				.unwrap_or_default();
			return match live.iter().find(|(name, _)| name == &entry.container_name) {
				Some((_, id)) if owner.is_empty() || *id == owner => {
					vec![(entry.container_name.clone(), Arc::clone(&entry.uploads))]
				}
				_ => Vec::new(),
			};
		}
		let Some(live) = live else {
			return Vec::new();
		};
		let Ok(records) = entry.uploads.lock() else {
			return Vec::new();
		};
		live.into_iter()
			.filter_map(|(name, id)| records.existing_replica(&id).map(|record| (name, record)))
			.collect()
	}

	/// The `service:path` of every rule whose upload record overflowed, each
	/// named once.
	pub(in crate::backends::engine::host_files::watch) fn rules_with_truncated_record(
		rule_entries: &[RuleEntry],
	) -> Vec<String> {
		let mut out: Vec<String> = Vec::new();
		for entry in rule_entries {
			let overflowed = entry.uploads.lock().is_ok_and(|u| u.any_overflowed());
			let id = format!("{}:{}", entry.service_name, entry.rule.path);
			if overflowed && !out.contains(&id) {
				out.push(id);
			}
		}
		out
	}
}

/// Largest number of paths one removal `rm` carries.
pub(super) const RM_BATCH_PATHS: usize = 128;
/// Largest number of bytes of paths one removal `rm` carries.
pub(super) const RM_BATCH_BYTES: usize = 16 * 1024;

/// Forget only `path` itself in `uploads`: the paths under it stay remembered.
fn forget_exact(uploads: &Mutex<Uploads>, path: &Path) {
	if let Ok(mut uploads) = uploads.lock() {
		uploads.forget_exact(path);
	}
}

/// Forget `path` in `uploads`, once its removal reached the container.
pub(super) fn forget(uploads: &Mutex<Uploads>, path: &Path) {
	if let Ok(mut uploads) = uploads.lock() {
		uploads.forget(path);
	}
}

#[cfg(all(test, unix))]
#[path = "events_tests.rs"]
mod tests;

#[cfg(all(test, unix))]
#[path = "events_refusal_tests.rs"]
mod refusal_tests;
