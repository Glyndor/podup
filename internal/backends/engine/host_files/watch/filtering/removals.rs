//! Removal of container paths the host no longer has: one batched `rm`, a
//! per-path fallback, and the hold of a removal the container refused until
//! its path changes.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Mutex;

use tracing::warn;

use crate::backends::engine::host_files::watch::filtering::events::{forget, sync_op_for, SyncOp};
use crate::backends::engine::host_files::watch::filtering::uploads::Uploads;
use crate::engine::Engine;
use crate::error::ComposeError;

impl Engine {
	/// Remove one batch of container paths with one `rm`; when that fails, each
	/// path is tried alone once. A path the host has again by now is left out.
	pub(super) async fn flush_removals(
		&self,
		container: &str,
		uploads: &Mutex<Uploads>,
		refused: &Mutex<HashSet<(String, PathBuf)>>,
		batch: Vec<(PathBuf, String)>,
	) {
		let batch: Vec<(PathBuf, String)> = batch
			.into_iter()
			.filter(|(host, _)| matches!(sync_op_for(host), Ok(SyncOp::Remove)))
			.collect();
		if batch.is_empty() {
			return;
		}
		let names: Vec<&str> = batch.iter().map(|(_, cpath)| cpath.as_str()).collect();
		let failed = match self.watch_exec(container, rm_argv(&names)).await {
			Ok(()) => {
				for (host, _) in &batch {
					forget(uploads, host);
				}
				return;
			}
			Err(e) => e,
		};
		// A batch of one path already was that removal: sending it again alone
		// would repeat the same `rm` and the same refusal.
		if let [(host, cpath)] = batch.as_slice() {
			note_failed_removal(container, refused, host, cpath, &failed);
			return;
		}
		for (host, cpath) in &batch {
			if !matches!(sync_op_for(host), Ok(SyncOp::Remove)) {
				continue;
			}
			match self.watch_exec(container, rm_argv(&[cpath.as_str()])).await {
				Ok(()) => forget(uploads, host),
				Err(e) => note_failed_removal(container, refused, host, cpath, &e),
			}
		}
	}
}

/// Hold a removal the container refused until its path changes; any other
/// failure is only logged and tried again at the next overflow.
fn note_failed_removal(
	container: &str,
	refused: &Mutex<HashSet<(String, PathBuf)>>,
	host: &std::path::Path,
	cpath: &str,
	e: &ComposeError,
) {
	if holds_refused_removal(e) {
		if let Ok(mut set) = refused.lock() {
			set.insert((container.to_string(), host.to_path_buf()));
		}
		warn!(
			"resync: {e}; the removal is not tried again until {} changes",
			host.display()
		);
	} else {
		warn!("resync: remove {cpath}: {e}");
	}
}

/// Whether a removal that failed is held until its path changes. Only a `rm`
/// that ran and exited non-zero is held: it was refused, and trying it again
/// changes nothing. An exec or engine failure, such as a container that is
/// stopping or a timeout, is tried again at the next overflow.
pub(super) fn holds_refused_removal(error: &ComposeError) -> bool {
	matches!(error, ComposeError::WatchExit(_))
}

/// The argv of one removal of `paths`: `rm -rf -- path...`. Each path is one
/// argument, so a name with a space, a newline, a leading dash or `$(...)` stays
/// what it is.
pub(super) fn rm_argv(paths: &[&str]) -> Vec<String> {
	let mut argv = vec!["rm".to_string(), "-rf".to_string(), "--".to_string()];
	argv.extend(paths.iter().map(|path| (*path).to_string()));
	argv
}
