//! The state of an extraction: what it has created so far.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

use rustix::fs;
use rustix::io::Errno;

use super::{file_identity, Directory, FileIdentity};

/// What an extraction has created so far, kept as identities and not as open
/// descriptors: a tree of thousands of files would otherwise run out of them.
#[derive(Default)]
pub(crate) struct ExtractionState {
	/// Regular files this extraction created. A hard link may only point at one.
	pub(super) files: HashSet<FileIdentity>,
	/// Directories in the order they were first visited, with the mode each is
	/// to end up with once everything inside it has been extracted.
	directories: Vec<PendingDirectory>,
	directory_indices: HashMap<FileIdentity, usize>,
}

struct PendingDirectory {
	path: PathBuf,
	identity: FileIdentity,
	mode: Option<u32>,
	/// Met on the way to an entry and not yet described by its own header.
	implicit: bool,
}

impl ExtractionState {
	pub(crate) fn record_file(&mut self, file: &File) -> io::Result<()> {
		self.files.insert(file_identity(&fs::fstat(file)?));
		Ok(())
	}

	/// Forget the file that `name` names in `dir`, before the name is unlinked or
	/// replaced. A name that does not exist forgets nothing.
	pub(crate) fn forget_name(&mut self, dir: &Directory, name: &OsStr) -> io::Result<()> {
		match fs::statat(&dir.0, name, fs::AtFlags::SYMLINK_NOFOLLOW) {
			Ok(stat) => {
				self.forget_unlinked(&stat);
				Ok(())
			}
			Err(Errno::NOENT) => Ok(()),
			Err(e) => Err(e.into()),
		}
	}

	/// Forget the file a name described by `stat` is about to lose. Only the last
	/// name of a file frees its number, so a file that another name still holds
	/// stays recorded. A number that is freed can be given to a file this
	/// extraction did not create, which must not pass for one it did.
	pub(super) fn forget_unlinked(&mut self, stat: &fs::Stat) {
		if stat.st_nlink <= 1 {
			self.files.remove(&file_identity(stat));
		}
	}

	/// Note a directory met at `path` (relative to the extraction root) on the way
	/// to an entry. Returns whether it had not been noted before, so the caller
	/// charges it.
	pub(crate) fn record_implicit(&mut self, dir: &Directory, path: &Path) -> io::Result<bool> {
		let identity = file_identity(&fs::fstat(&dir.0)?);
		if self.directory_indices.contains_key(&identity) {
			return Ok(false);
		}
		self.push_directory(identity, path, None, true);
		Ok(true)
	}

	/// Note a directory from its own header at `path`. A repeated header only
	/// updates the mode it is to end up with. Returns whether the directory was
	/// met earlier on the way to an entry and this is its first header, so the
	/// caller gives back the charge taken then.
	pub(crate) fn record_header(
		&mut self,
		dir: &Directory,
		path: &Path,
		mode: Option<u32>,
	) -> io::Result<bool> {
		let identity = file_identity(&fs::fstat(&dir.0)?);
		if let Some(&index) = self.directory_indices.get(&identity) {
			let pending = &mut self.directories[index];
			if mode.is_some() {
				pending.mode = mode;
			}
			let refund = pending.implicit;
			pending.implicit = false;
			return Ok(refund);
		}
		self.push_directory(identity, path, mode, false);
		Ok(false)
	}

	fn push_directory(
		&mut self,
		identity: FileIdentity,
		path: &Path,
		mode: Option<u32>,
		implicit: bool,
	) {
		self.directory_indices
			.insert(identity, self.directories.len());
		self.directories.push(PendingDirectory {
			path: path.to_path_buf(),
			identity,
			mode,
			implicit,
		});
	}

	/// Give every directory its final mode, the ones inside first. Each is
	/// reached again from the pinned root without following links and must be
	/// the directory that was recorded.
	pub(crate) fn finish_directory_modes(
		self,
		root: &Directory,
		flattened_wrapper: Option<&OsStr>,
	) -> io::Result<()> {
		for pending in self.directories.into_iter().rev() {
			let Some(mode) = pending.mode else { continue };
			let path = match flattened_wrapper {
				Some(wrapper) => pending
					.path
					.strip_prefix(Path::new(wrapper))
					.unwrap_or(&pending.path),
				None => &pending.path,
			};
			// The removed wrapper contributes no mode to the destination root.
			if path.as_os_str().is_empty() {
				continue;
			}
			let (parent, name) = root.parent(path, false)?;
			let dir = parent.child(&name, false)?;
			if file_identity(&fs::fstat(&dir.0)?) != pending.identity {
				return Err(io::Error::other(format!(
					"cp: directory changed while it was being extracted: {}",
					pending.path.display()
				)));
			}
			dir.chmod(mode)?;
		}
		Ok(())
	}
}
