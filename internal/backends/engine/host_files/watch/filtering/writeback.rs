//! Per-path write-back detection for watch rules (#1985).
//!
//! `writes_back` decides whether copying a single changed path into a
//! container would land in a bind mount the rule also watches. The
//! rule-wide check that lived in `bind_mount_feedback` was only able to
//! recognise a few shapes; this module knows the bind sources per target
//! and answers the question for any container path.
//!
//! ## Inputs
//!
//! - `EffectiveMount`: one entry per service volume/target, recording the
//!   in-container path and, for binds, the canonicalised host source and
//!   the read-only flag. Named volumes and tmpfs entries carry
//!   `bind_source: None` and are inert here (a copy into them does not
//!   touch the host).
//! - `container_path`: the in-container path the sync would write or
//!   remove, computed from the host path and the rule target through
//!   `plan_sync_placement` + `join_container_path`.
//! - `watched_root`: the rule's absolute host path, canonicalised by the
//!   caller (the watch loop canonicalises on entry).
//!
//! ## Algorithm
//!
//! Pick the mount whose `target` is the **longest** component-wise prefix
//! of `container_path`. If that mount is not a bind, or is read-only, the
//! answer is `None`. Otherwise the host path the copy would land on is
//! `bind_source.join(container_path minus target)`, and the function
//! returns `Some(host_path)` when that host path equals `watched_root` or
//! sits under it (component-wise).
//!
//! The "longest prefix" step is what closes the carve-out cases: a more
//! specific named volume or tmpfs mounted under a wider bind takes
//! precedence for paths that land inside the carve-out, so the bind is
//! not the write-back target there. The `bind_feedback` check that lived
//! in `placement` only recognised one shape of this; the per-path check
//! handles every component.
//!
//! ## Side-effect-free
//!
//! No filesystem or daemon calls. `effective_mounts` does canonicalise
//! the bind source once at watch start so the per-path comparison is
//! lexical; a canonicalisation failure falls back to the resolved path.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use tracing::debug;

use crate::compose::dependencies::{parse_volumes_from_entry, VolumesFromMode, VolumesFromRef};
use crate::compose::types::{ComposeFile, Service};
use crate::engine::container::resolve_bind_source;
use crate::engine::volume_mounts::{bind_mounts, mount_targets};
use crate::error::{ComposeError, Result};

use crate::backends::engine::host_files::watch::actions::entry_is_unsyncable;
use crate::backends::engine::host_files::watch::events;
use crate::backends::engine::host_files::watch::filtering::ignore_filter::RuleFilter;
use crate::backends::engine::host_files::watch::filtering::uploads::Uploads;
use crate::backends::engine::host_files::watch::placement::{
	join_container_path, normalise_container_path, plan_remove_placement, RuleShape, SyncPlacement,
};
use crate::backends::engine::host_files::watch::Engine;

/// One effective mount the watch loop considers when answering
/// `writes_back`. The vector is computed once per service at watch start
/// and shared by every rule of that service.
#[derive(Debug, Clone)]
pub(in crate::backends::engine::host_files::watch) struct EffectiveMount {
	/// Container-side path of the mount. Compared component-wise against
	/// the in-container path of the change.
	pub(in crate::backends::engine::host_files::watch) target: String,
	/// Canonicalised host path for bind mounts, `None` for named volumes
	/// and tmpfs entries (a copy into them never touches the host).
	pub(in crate::backends::engine::host_files::watch) bind_source: Option<PathBuf>,
	/// Parsed read-only flag from the bind. `false` for non-bind entries.
	pub(in crate::backends::engine::host_files::watch) read_only: bool,
	/// The `volumes_from` entry of a placeholder, for a reference whose mounts
	/// are not known here. The removal of a directory is refused while one is
	/// present, since it may hold a bind mount the watch cannot see.
	pub(in crate::backends::engine::host_files::watch) unresolved: Option<String>,
}

/// Build one `EffectiveMount` per `mount_targets(service)` entry, filling
/// `bind_source` and `read_only` from the matching `BindMountRef` when the
/// target is a bind. The walk goes through `mount_targets` so a tmpfs
/// without a corresponding bind entry shows up as `bind_source: None`,
/// the same way a named volume does; both are skipped by `writes_back`.
pub(in crate::backends::engine::host_files::watch) fn effective_mounts(
	service: &Service,
	base_dir: &Path,
) -> Vec<EffectiveMount> {
	let binds = bind_mounts(service);
	let mut out: Vec<EffectiveMount> = Vec::with_capacity(mount_targets(service).len());
	for target in mount_targets(service) {
		if let Some(b) = binds.iter().find(|b| b.target == target) {
			let resolved = resolve_bind_source(&b.source, base_dir);
			let canon =
				std::fs::canonicalize(&resolved).unwrap_or_else(|_| PathBuf::from(&resolved));
			out.push(EffectiveMount {
				target,
				bind_source: Some(canon),
				read_only: b.read_only,
				unresolved: None,
			});
		} else {
			out.push(EffectiveMount {
				target,
				bind_source: None,
				read_only: false,
				unresolved: None,
			});
		}
	}
	out
}

/// The mounts a service has in the container: its own, then those it takes
/// from the services it names in `volumes_from`, transitively. A reference
/// that names no service of this file (a container outside the project, or an
/// unknown name) adds a placeholder marked [`EffectiveMount::unresolved`].
pub(in crate::backends::engine::host_files::watch) fn effective_mounts_for(
	file: &ComposeFile,
	service_name: &str,
	base_dir: &Path,
) -> Vec<EffectiveMount> {
	let mut visited = HashSet::new();
	inherited_mounts(file, service_name, base_dir, &mut visited)
}

fn inherited_mounts(
	file: &ComposeFile,
	service_name: &str,
	base_dir: &Path,
	visited: &mut HashSet<String>,
) -> Vec<EffectiveMount> {
	let Some(service) = file.services.get(service_name) else {
		return Vec::new();
	};
	if !visited.insert(service_name.to_string()) {
		return Vec::new();
	}
	let mut out = effective_mounts(service, base_dir);
	for entry in &service.volumes_from {
		let (reference, mode) = parse_volumes_from_entry(entry);
		let read_only = mode == VolumesFromMode::Explicit("ro");
		match reference {
			VolumesFromRef::Service(name) if file.services.contains_key(name) => {
				for mut mount in inherited_mounts(file, name, base_dir, visited) {
					mount.read_only |= read_only;
					out.push(mount);
				}
			}
			_ => out.push(EffectiveMount {
				target: "/".to_string(),
				bind_source: None,
				read_only: false,
				unresolved: Some(entry.clone()),
			}),
		}
	}
	// `visited` holds the services on the current path only: a service reached
	// by two routes contributes its mounts through each of them, so the route
	// that is read-only is not lost to the one that came first.
	visited.remove(service_name);
	out
}

/// True when a copy of `container_path` into the container would land on
/// the host at a path under `watched_root`, i.e. when the watcher would
/// pick the change back up and loop. Returns the host path the copy
/// would land on when it does write back, `None` otherwise.
///
/// Component-wise prefixes throughout: `/app` covers `/app/src` but not
/// `/application`. A path inside a more specific mount (a volume or a
/// tmpfs under the bind) does not write back, even when the wider bind
/// does; the longest matching `target` wins. A read-only bind cannot
/// write back, so it also returns `None`, and so does a target that a
/// read-only `volumes_from` route reaches, whatever the order of the lists.
pub(in crate::backends::engine::host_files::watch) fn writes_back(
	mounts: &[EffectiveMount],
	container_path: &str,
	watched_root: &Path,
) -> Option<PathBuf> {
	let normalised = normalise_container_path("/", container_path);
	let container_parts = path_components(&normalised);
	// Longest component-wise prefix wins; a mount at `/` has length 0 and
	// covers every path.
	let mut best: Option<(usize, &EffectiveMount)> = None;
	for m in mounts {
		let mount_target = normalise_container_path("/", &m.target);
		let mount_parts = path_components(&mount_target);
		if mount_parts.len() > container_parts.len() {
			continue;
		}
		if container_parts[..mount_parts.len()] != mount_parts[..] {
			continue;
		}
		if best.is_none_or(|(len, _)| mount_parts.len() > len) {
			best = Some((mount_parts.len(), m));
		}
	}
	let (best_len, mount) = best?;
	let bind_source = mount.bind_source.as_ref()?;
	// A target that a read-only route reaches too is read-only, whichever of the
	// routes is listed first: the answer must not depend on the order of the
	// `volumes_from` lists.
	let best_target = normalise_container_path("/", &mount.target);
	let best_parts = path_components(&best_target);
	let mut read_only_route = false;
	for m in mounts.iter().filter(|m| m.read_only) {
		let target = normalise_container_path("/", &m.target);
		read_only_route |= path_components(&target) == best_parts;
	}
	if mount.read_only || read_only_route {
		return None;
	}
	let stripped: Vec<&str> = container_parts[best_len..].to_vec();
	let mut host_path = bind_source.clone();
	for component in &stripped {
		host_path.push(component);
	}
	if host_under_watched(&host_path, watched_root) {
		Some(host_path)
	} else {
		None
	}
}

/// True when `host_path` equals `watched_root` or sits under it,
/// component-wise (lexical, the canonicalised form is the caller's
/// responsibility: the loop canonicalises `watched_root` on entry and
/// `effective_mounts` canonicalises bind sources).
fn host_under_watched(host_path: &Path, watched_root: &Path) -> bool {
	let host_parts = path_components_host(host_path);
	let root_parts = path_components_host(watched_root);
	if host_parts.len() < root_parts.len() {
		return false;
	}
	host_parts[..root_parts.len()] == root_parts[..]
}

/// Split a container-style absolute path into its non-empty components.
/// `/` produces an empty vec, which is how the "longest prefix" walk
/// recognises a root mount that covers every container path.
fn path_components(path: &str) -> Vec<&str> {
	path_components_iter(path.split('/'))
}

/// Same shape for a host `Path`. Components are the `OsStr` rendered as
/// `&str`; non-UTF-8 paths would silently not match, but every host path
/// the rule ever sees comes from `effective_mounts` (canonicalised from
/// the compose file) or from the watcher's own canonicalisation, both of
/// which are UTF-8.
fn path_components_host(path: &Path) -> Vec<String> {
	let mut out = Vec::new();
	for c in path.components() {
		// `Component::as_os_str` is `&OsStr`; the only way it lands in
		// here is a UTF-8 path (compose file paths are UTF-8 on Unix and
		// Windows alike; canonicalisation does not change that), so the
		// `unwrap` is the right shape.
		let s = c.as_os_str().to_str().unwrap_or("").to_string();
		if !s.is_empty() {
			out.push(s);
		}
	}
	out
}

fn path_components_iter<'a, I: IntoIterator<Item = &'a str>>(parts: I) -> Vec<&'a str> {
	parts.into_iter().filter(|c| !c.is_empty()).collect()
}

impl Engine {
	/// Run the sync step for a rule unless the change would write back into
	/// the watched tree through one of the service's bind mounts. The
	/// restart, rebuild or exec part of a `sync+restart` / `sync+exec`
	/// action still runs; this only gates the sync upload/remove.
	pub(in crate::backends::engine::host_files::watch) async fn maybe_sync(
		&self,
		entry: &crate::backends::engine::host_files::watch::RuleEntry,
		path: &Path,
		ensured: &mut HashSet<(String, String)>,
	) -> Result<()> {
		let Some(target) = &entry.rule.target else {
			return Ok(());
		};
		// Refuse paths whose components are not valid UTF-8: `container_rel`
		// renders each component lossily, so two distinct host paths
		// (`<0xff>/keep.txt`, `<0xfe>/keep.txt`, `\u{FFFD}/keep.txt`) would
		// all map to the same container path and one would overwrite or
		// delete another's copy. The check runs against the path relative
		// to the rule root, which is what the upload would key under: a
		// single-file rule that watched a non-UTF-8 name would otherwise
		// skip the `entry_name` (it is the rule root itself) and the
		// descendant walk would do the same.
		let rel = path.strip_prefix(&entry.abs_path).unwrap_or(path);
		if entry_is_unsyncable(rel) {
			return Err(ComposeError::Watch(format!(
				"{} is not valid UTF-8; it is not synced",
				path.display()
			)));
		}
		// Decide upload/remove once, here, and hand the result to the
		// dispatch. A second `sync_op_for` call inside the dispatch would
		// race the host filesystem: the first call sees the file as present
		// and chooses Upload, the second sees it gone and chooses Remove,
		// and the `rm` then runs on a container path that maps back to a
		// different host file.
		let op = events::sync_op_for(path);
		let removed = matches!(op, Ok(events::SyncOp::Remove));
		// An event that names a path ends the hold a refused removal left on
		// it: the next overflow may retry that removal again.
		if let Ok(mut refused) = entry.refused_removals.lock() {
			refused.remove(&(entry.container_name.clone(), path.to_path_buf()));
		}
		let result = self
			.dispatch_sync(
				&entry.container_name,
				&entry.abs_path,
				path,
				target,
				ensured,
				&entry.mounts,
				&entry.abs_path,
				entry.shape,
				op,
				Some(&RuleFilter::for_rule(entry, &self.base_dir)),
				&entry.uploads,
			)
			.await;
		// The record of uploads follows what reached the container: an upload
		// remembers what it sent (in the sync), a removal forgets the path.
		if result.is_ok() && removed {
			if let Ok(mut uploads) = entry.uploads.lock() {
				uploads.forget(path);
			}
		}
		result
	}

	/// Pick the right sync dispatch for the changed path: copy on a change,
	/// remove on a deletion. The decision is taken from the host filesystem
	/// by the caller (a debounce batch that contains a write and a remove
	/// of the same file inside 100 ms dispatches each path correctly: the
	/// file the host still has gets uploaded, the file the host has dropped
	/// gets removed) and passed in here as `op`, so this function never
	/// re-stats the path.
	///
	/// `mounts` and `watched_root` are passed down to the per-entry filter
	/// that drops descendants whose container path lands in a deeper bind
	/// that maps back into the watched tree. The earlier rule-wide check
	/// (`writes_back` on the changed path alone) is a special case of the
	/// per-entry check: the root is also evaluated, and a directory that
	/// matches the loop pattern only on a non-root descendant still
	/// produces a sync that drops the loop-causing entry while keeping
	/// every safe entry. The same filter, in the `Remove` branch, refuses
	/// a removal whose container path maps back to a different host file
	/// (the rule `target: /app` plus `"./src:/app"` would `rm /app/b.txt`
	/// and erase the unrelated host file `src/b.txt`).
	// Each argument is a separate input of one sync step; a struct would only rename the list.
	#[allow(clippy::too_many_arguments)]
	pub(in crate::backends::engine::host_files::watch) async fn dispatch_sync(
		&self,
		container: &str,
		root: &Path,
		changed: &Path,
		target: &str,
		ensured: &mut HashSet<(String, String)>,
		mounts: &[EffectiveMount],
		watched_root: &Path,
		shape: RuleShape,
		op: std::result::Result<events::SyncOp, std::io::Error>,
		filter: Option<&RuleFilter>,
		uploads: &Arc<Mutex<Uploads>>,
	) -> Result<()> {
		match op {
			Ok(events::SyncOp::Upload) => {
				self.sync_to_container(
					container,
					root,
					changed,
					target,
					ensured,
					mounts,
					watched_root,
					filter,
					uploads,
				)
				.await
			}
			Ok(events::SyncOp::Remove) => {
				// The guard and the `rm` share one placement, so they cannot disagree.
				let placement = plan_remove_placement(shape, root, changed, target);
				if removal_guard(&placement, shape, mounts, watched_root)?.is_none() {
					return Ok(());
				}
				self.remove_from_container(container, placement, changed)
					.await
			}
			Err(e) => Err(ComposeError::Watch(format!(
				"cannot read {}: {e}; leaving the container copy as it is",
				changed.display()
			))),
		}
	}
}

/// The container path a removal of `placement` deletes, after the guards that keep
/// it inside the rule's mapped area: the rule's own target and anything that would
/// cross a mount are refused. `None` when the path is bind-mounted back into the
/// watched tree, so the removal is skipped.
pub(in crate::backends::engine::host_files::watch) fn removal_guard(
	placement: &SyncPlacement,
	shape: RuleShape,
	mounts: &[EffectiveMount],
	watched_root: &Path,
) -> Result<Option<String>> {
	let container_path = join_container_path(placement);
	if container_path == "/" || container_path.trim() == placement.dest_dir.trim() {
		return Err(ComposeError::Watch(format!(
			"sync: refusing to remove the rule target directory {container_path}"
		)));
	}
	if let Some(host) = writes_back(mounts, &container_path, watched_root) {
		debug!(
			"skip removal of {container_path}: it is bind-mounted back to {}",
			host.display()
		);
		return Ok(None);
	}
	// Recursive deletion must not cross a mount boundary, even when
	// that mount's host source is outside the watched tree. Compare
	// container components, not host Path syntax (also on Windows).
	let normalised = normalise_container_path("/", &container_path);
	let removed_parts = path_components(&normalised);
	if matches!(shape, RuleShape::Directory)
		&& mounts.iter().any(|mount| {
			let target = normalise_container_path("/", &mount.target);
			path_components(&target).starts_with(&removed_parts)
		}) {
		return Err(ComposeError::Watch(
			"sync: refusing to remove a directory containing a mount".into(),
		));
	}
	// A volumes_from reference this file does not resolve may bring a
	// bind mount under the directory, which the check above cannot see.
	if matches!(shape, RuleShape::Directory) {
		if let Some(reference) = mounts.iter().find_map(|m| m.unresolved.as_deref()) {
			return Err(ComposeError::Watch(format!(
	"sync: refusing to remove a directory that may contain a mount inherited through volumes_from: {reference}"
)));
		}
	}
	Ok(Some(container_path))
}

// ---------------------------------------------------------------------------
// Unit tests
// ---------------------------------------------------------------------------

#[cfg(test)]
#[path = "writeback_tests.rs"]
mod tests;
