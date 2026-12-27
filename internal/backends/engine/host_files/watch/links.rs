//! The startup scan for symlinked directories under a watched directory.
//!
//! The watcher does not follow links, so a change under a linked directory is
//! never seen. The session names each such link once, at start. The scan runs
//! in the blocking pool while the watchers are registered, and the session
//! waits for it for at most [`LINK_SCAN_WAIT`]: a scan that does not end (a
//! dead network share) must not hold the start.

use std::collections::HashSet;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::time::Duration;

use tokio::task::JoinHandle;

use super::{RuleEntry, RuleShape};

/// How long a session waits for the link scans before it goes on without
/// their warnings.
pub(super) const LINK_SCAN_WAIT: Duration = Duration::from_secs(2);

/// One rule's link scan, running in the blocking pool.
pub(super) struct LinkScan {
	pub(super) service: String,
	pub(super) root: PathBuf,
	pub(super) scan: JoinHandle<Vec<PathBuf>>,
}

/// The symlinks to directories inside `root`, each as a path under `root`. The
/// links themselves are read with `symlink_metadata`, and the directory a link
/// points at is not walked. A link to a file is not named: that file is synced
/// as a link, so nothing under it is missed.
pub(super) fn linked_directories(root: &Path) -> Vec<PathBuf> {
	let mut out = Vec::new();
	let Ok(entries) = std::fs::read_dir(root) else {
		return out;
	};
	for entry in entries.flatten() {
		let path = entry.path();
		match std::fs::symlink_metadata(&path) {
			Ok(meta) if meta.file_type().is_symlink() => {
				if std::fs::metadata(&path).is_ok_and(|target| target.is_dir()) {
					out.push(path);
				}
			}
			Ok(meta) if meta.is_dir() => out.extend(linked_directories(&path)),
			_ => {}
		}
	}
	out
}

/// Starts one scan per directory rule, each rule once however many replicas
/// it has.
pub(super) fn start_link_scans(rule_entries: &[RuleEntry]) -> Vec<LinkScan> {
	let mut seen: HashSet<(String, String)> = HashSet::new();
	let mut scans = Vec::new();
	for entry in rule_entries {
		if !matches!(entry.shape, RuleShape::Directory) {
			continue;
		}
		if !seen.insert((entry.service_name.clone(), entry.rule.path.clone())) {
			continue;
		}
		let root = entry.abs_path.clone();
		let scan_root = root.clone();
		scans.push(LinkScan {
			service: entry.service_name.clone(),
			root,
			scan: tokio::task::spawn_blocking(move || linked_directories(&scan_root)),
		});
	}
	scans
}

/// Waits for a scan's result. A panicked or cancelled scan is an error text.
pub(super) async fn finish(scan: JoinHandle<Vec<PathBuf>>) -> Result<Vec<PathBuf>, String> {
	scan.await.map_err(|e| e.to_string())
}

/// The warning lines of one link scan, waiting for it no longer than `deadline`.
/// A scan that ends in time names its links; one that does not is given up
/// on with a single line, and the session goes on without its warnings.
pub(super) async fn link_lines(
	service: &str,
	root: &Path,
	scan: impl Future<Output = Result<Vec<PathBuf>, String>>,
	deadline: tokio::time::Instant,
) -> Vec<String> {
	match tokio::time::timeout_at(deadline, scan).await {
		Ok(Ok(links)) => links
			.iter()
			.map(|link| {
				format!(
					"{service}: {} is a link and the watcher does not follow links, so changes under it are not synced",
					link.display()
				)
			})
			.collect(),
		Ok(Err(e)) => vec![format!(
			"{service}: could not look for links under {}: {e}",
			root.display()
		)],
		Err(_) => vec![format!(
			"{service}: the links under {} could not be checked in time; the watch goes on without the link warning",
			root.display()
		)],
	}
}
