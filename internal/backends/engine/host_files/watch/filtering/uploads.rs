//! The host paths a sync rule has uploaded, remembered so that an overflow
//! resync can mirror the removals whose events the full queue dropped.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::backends::engine::host_files::watch::placement::RuleShape;

/// Most paths one rule remembers. Past it the record stops growing and is
/// marked as overflowed, so the resync can no longer name every deletion it
/// missed.
pub(in crate::backends::engine::host_files::watch) const UPLOAD_RECORD_CAP: usize = 65_536;

/// The paths one rule has uploaded and not yet seen removed. A rule whose
/// service had no running replica at the start also keeps one record per
/// replica it acted on, keyed by the container id, so a removal reaches only
/// the replicas that received the file.
#[derive(Debug, Default)]
pub(in crate::backends::engine::host_files::watch) struct Uploads {
	paths: BTreeSet<PathBuf>,
	overflowed: bool,
	replicas: BTreeMap<String, Arc<Mutex<Uploads>>>,
	/// The container names of the replicas that ran when the session started and
	/// have their own entry of the rule. A placeholder entry leaves them out, so
	/// each replica is acted on by one entry only.
	covered: BTreeSet<String>,
	/// The container id this record was made for, empty when not known. A record of
	/// a running entry belongs to that container only.
	owner: String,
}

impl Uploads {
	/// A record for a placeholder entry that leaves the containers named
	/// `covered` out.
	pub(in crate::backends::engine::host_files::watch) fn with_covered(
		covered: impl IntoIterator<Item = String>,
	) -> Self {
		Self {
			covered: covered.into_iter().collect(),
			..Self::default()
		}
	}

	/// A record for the running container `id`.
	pub(in crate::backends::engine::host_files::watch) fn of_container(id: &str) -> Self {
		Self {
			owner: id.to_string(),
			..Self::default()
		}
	}

	/// The container id this record was made for; empty when not known.
	pub(in crate::backends::engine::host_files::watch) fn container_id(&self) -> &str {
		&self.owner
	}

	/// True when some replica that ran at the start has its own entry, so the
	/// rule is acted on through that entry as well.
	pub(in crate::backends::engine::host_files::watch) fn covers_running(&self) -> bool {
		!self.covered.is_empty()
	}

	/// True when the container named `name` has its own entry.
	pub(in crate::backends::engine::host_files::watch) fn is_covered(&self, name: &str) -> bool {
		self.covered.contains(name)
	}

	/// The record of the replica with container id `id`, created empty the
	/// first time it is asked for.
	pub(in crate::backends::engine::host_files::watch) fn replica(
		&mut self,
		id: &str,
	) -> Arc<Mutex<Uploads>> {
		Arc::clone(self.replicas.entry(id.to_string()).or_default())
	}

	/// The record of the replica with container id `id`, when one exists.
	pub(in crate::backends::engine::host_files::watch) fn existing_replica(
		&self,
		id: &str,
	) -> Option<Arc<Mutex<Uploads>>> {
		self.replicas.get(id).map(Arc::clone)
	}

	/// True when this record, or the record of one of its replicas, overflowed.
	pub(in crate::backends::engine::host_files::watch) fn any_overflowed(&self) -> bool {
		self.overflowed
			|| self
				.replicas
				.values()
				.any(|record| record.lock().is_ok_and(|uploads| uploads.overflowed()))
	}

	/// Remember `path` as uploaded. Past [`UPLOAD_RECORD_CAP`] the path is not
	/// kept and the record is marked as overflowed.
	pub(in crate::backends::engine::host_files::watch) fn remember(&mut self, path: &Path) {
		if self.paths.contains(path) {
			return;
		}
		if self.paths.len() < UPLOAD_RECORD_CAP {
			self.paths.insert(path.to_path_buf());
		} else {
			self.overflowed = true;
		}
	}

	/// Forget `path` and every remembered path under it, once its removal has
	/// reached the container. The paths under `path` sit in one run of the
	/// sorted set, so the scan stops at the first path past them.
	pub(in crate::backends::engine::host_files::watch) fn forget(&mut self, path: &Path) {
		let under: Vec<PathBuf> = self
			.paths
			.range::<Path, _>((Bound::Included(path), Bound::Unbounded))
			.take_while(|p| p.starts_with(path))
			.cloned()
			.collect();
		for p in &under {
			self.paths.remove(p);
		}
	}

	/// Forget `path` alone, keeping the paths under it.
	pub(in crate::backends::engine::host_files::watch) fn forget_exact(&mut self, path: &Path) {
		self.paths.remove(path);
	}

	/// True when `path` is remembered.
	#[cfg(test)]
	pub(in crate::backends::engine::host_files::watch) fn contains(&self, path: &Path) -> bool {
		self.paths.contains(path)
	}

	/// Remember what one upload sent: each entry of its archive, as the packer
	/// wrote it, mapped to the host path it came from. The host is not read, so a
	/// file that was packed and deleted since is still remembered. For a
	/// directory rule the entries are relative to `root`; a single-file rule's
	/// one entry is `root` itself. The root directory is never remembered.
	pub(in crate::backends::engine::host_files::watch) fn remember_sent(
		&mut self,
		root: &Path,
		shape: RuleShape,
		sent: &[String],
	) {
		for entry in sent {
			let host = match shape {
				RuleShape::File => root.to_path_buf(),
				RuleShape::Directory if entry.is_empty() => continue,
				RuleShape::Directory => root.join(entry),
			};
			if matches!(shape, RuleShape::Directory) && host == root {
				continue;
			}
			self.remember(&host);
		}
	}

	/// The remembered paths, in path order.
	pub(in crate::backends::engine::host_files::watch) fn snapshot(&self) -> Vec<PathBuf> {
		self.paths.iter().cloned().collect()
	}

	/// True once a path was dropped because the record was full.
	pub(in crate::backends::engine::host_files::watch) fn overflowed(&self) -> bool {
		self.overflowed
	}
}

#[cfg(test)]
#[path = "uploads_tests.rs"]
mod tests;
