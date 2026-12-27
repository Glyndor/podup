//! Container-side removal of a host deletion for `sync` watch rules.
//!
//! The dispatch loop computes the container placement; this file issues the
//! `rm` exec that mirrors the deletion inside the container.

use std::path::Path;

use tracing::info;

use crate::error::{ComposeError, Result};

use super::placement::{join_container_path, RuleShape, SyncPlacement};
use super::Engine;

impl Engine {
	/// Mirror a host-side removal into the container.
	///
	/// Bounded: the path inside the container is computed from the rule's
	/// `path` and `target` only (no caller-supplied path), and only entries
	/// inside the target directory are issued. A removal of the target
	/// directory itself is refused; that is a different operation (the entire
	/// mapped area), not an entry delete, and would otherwise `rm -rf` the
	/// destination.
	///
	/// `placement` is the resolved container placement the dispatch loop
	/// already computed: passing it in keeps the guard upstream (which
	/// short-circuits a removal whose container path maps back into the
	/// watched tree) and the `rm` here on the same container path, so the
	/// check and the operation cannot disagree.
	///
	/// The container-side deletion is a `rm -rf` exec rather than a DELETE
	/// against the archive endpoint. libpod's archive DELETE was answered
	/// with `405 Method Not Allowed` (measured on Podman 6.2.0, 2026-11-22; the endpoint documents
	/// only GET/PUT/HEAD), and the engine contract here is "the file is
	/// gone inside the container"; both paths satisfy it. Matching docker
	/// compose's own watch handler (#17 in their tar syncer upstream), which
	/// uses `rm -rf` for the same reason.
	pub(in crate::backends::engine::host_files::watch) async fn remove_from_container(
		&self,
		container: &str,
		placement: SyncPlacement,
		removed: &Path,
	) -> Result<()> {
		let container_path = join_container_path(&placement);
		if container_path == "/" || container_path.trim() == placement.dest_dir.trim() {
			// Refuse to delete the rule's own target directory; see the
			// function-level note. A single-file rule's `dest_dir` is the
			// parent of the entry (e.g. `/app`), so this guard fires when
			// the rule target is a bare directory and the changed path is
			// the directory itself, which is what the function-level note
			// describes.
			return Err(ComposeError::Watch(format!(
				"sync: refusing to remove the rule target directory {container_path}"
			)));
		}
		// A directory rule mirrors a tree, so the removed entry can be a
		// directory: `rm -f` refuses one ("Is a directory"), the removal
		// never happened, and the directory stayed inside the container.
		// `rm -rf` removes the entry and the subtree under it, and the
		// path is bounded by the rule's `path`/`target` (the entry name is
		// relative to the rule's root and carries no `..`), so the
		// recursion cannot leave the mapped area. It also swallows the
		// missing-entry case (the entry was already gone inside the
		// container, which is fine).
		//
		// A single-file rule mirrors one file, and `rm -f` is enough
		// there: the target is a file, and a directory sitting at that
		// path is not the rule's to delete.
		let recursive = matches!(placement.shape, RuleShape::Directory);
		let argv = vec![
			"rm".to_string(),
			if recursive { "-rf" } else { "-f" }.to_string(),
			"--".to_string(),
			container_path.clone(),
		];
		self.watch_exec(container, argv)
			.await
			.map_err(|e| match e {
				ComposeError::WatchExit(text) => {
					ComposeError::WatchExit(format!("sync: remove {container_path}: {text}"))
				}
				other => ComposeError::Watch(format!("sync: remove {container_path}: {other}")),
			})?;
		info!(
			"removed {container_path} from {container} ({})",
			removed.display()
		);
		Ok(())
	}
}
