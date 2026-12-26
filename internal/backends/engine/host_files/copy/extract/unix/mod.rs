//! Unix extraction keeps every filesystem operation relative to open directories.

pub(super) mod directory;
mod limits;
mod sparse;

use std::fs::File;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};

use rustix::fs::{self, Timespec, Timestamps};

use self::directory::{Directory, ExtractionState};
use self::limits::{Limits, MAX_PATH_COMPONENTS};
use super::destination::destination_refusal;
use crate::error::{ComposeError, Result};

const TOO_MANY_ENTRIES: &str = "cp: container archive holds too many entries";

/// Route buffered copies while retaining the selected destination descriptors.
pub(in crate::backends::engine::host_files::copy) fn extract_archive(
	bytes: &[u8],
	dst: &Path,
) -> Result<()> {
	if let Some(refusal) = destination_refusal(dst) {
		return Err(refusal);
	}
	if let Ok(root) = Directory::open_host(dst) {
		return extract(bytes, &root);
	}
	let parent_path = dst
		.parent()
		.filter(|p| !p.as_os_str().is_empty())
		.unwrap_or_else(|| Path::new("."));
	let parent = Directory::open_host(parent_path).map_err(|e| {
		if e.kind() == io::ErrorKind::NotFound {
			ComposeError::Copy(format!("cp: no such directory: {}", parent_path.display()))
		} else {
			ComposeError::Io(e)
		}
	})?;
	let name = dst
		.file_name()
		.ok_or_else(|| ComposeError::Copy("cp: destination has no filename".into()))?;
	if !super::archive::archive_contains_dir(bytes)? {
		if super::archive::has_trailing_separator(dst) {
			return Err(ComposeError::Copy(format!(
				"cp: no such directory: {}",
				dst.display()
			)));
		}
		return single_file(bytes, &parent, name, dst);
	}
	// mkdirat/openat operate on the same pinned parent. A concurrent symlink
	// replacement is rejected by child(), including after successful mkdirat.
	let root = parent.child(name, true).map_err(|e| {
		ComposeError::Copy(format!(
			"cp: cannot copy a directory to {}: {e}",
			dst.display()
		))
	})?;
	let state = extract_pending(bytes, &root)?;
	let wrapper = root.flatten().map_err(ComposeError::Io)?;
	state
		.finish_directory_modes(&root, wrapper.as_deref())
		.map_err(ComposeError::Io)
}

fn single_file<R: Read>(
	bytes: R,
	parent: &Directory,
	name: &std::ffi::OsStr,
	dst: &Path,
) -> Result<()> {
	let mut archive = tar::Archive::new(bytes);
	let mut written = false;
	for entry in archive.entries().map_err(ComposeError::Io)? {
		let mut entry = entry.map_err(ComposeError::Io)?;
		if entry.header().entry_type() != tar::EntryType::Regular || written {
			return Err(ComposeError::Unsupported(format!(
				"cp: destination {} is not a directory but the source is not a single file",
				dst.display()
			)));
		}
		let output = fill_file(parent, name, |output| copy_entry(&mut entry, output))?;
		apply_mode(&output, entry.header())?;
		written = true;
	}
	if !written {
		return Err(ComposeError::Build(
			"cp: container archive was empty".into(),
		));
	}
	Ok(())
}

/// Consume a tar stream without ever reopening the extraction root by name.
pub(super) fn extract<R: Read>(src: R, root: &Directory) -> Result<()> {
	extract_pending(src, root)?
		.finish_directory_modes(root, None)
		.map_err(ComposeError::Io)
}

/// Keep directories accessible until extraction and optional flattening finish.
fn extract_pending<R: Read>(src: R, root: &Directory) -> Result<ExtractionState> {
	extract_limited(src, root, Limits::default())
}

fn extract_limited<R: Read>(
	src: R,
	root: &Directory,
	mut limits: Limits,
) -> Result<ExtractionState> {
	let mut archive = tar::Archive::new(src);
	let mut state = ExtractionState::default();
	for entry in archive.entries().map_err(ComposeError::Io)? {
		let mut entry = entry.map_err(ComposeError::Io)?;
		let kind = entry.header().entry_type();
		if kind.is_pax_global_extensions()
			|| kind.is_pax_local_extensions()
			|| kind.is_gnu_longname()
			|| kind.is_gnu_longlink()
		{
			continue;
		}
		if !limits.take_entry() {
			return Err(ComposeError::Build(TOO_MANY_ENTRIES.into()));
		}
		let path = archive_path(&entry.path().map_err(ComposeError::Io)?)?;
		if path.as_os_str().is_empty() {
			continue;
		}
		let mut over_budget = false;
		let found = root.parent_with(&path, true, |dir, walked| match dir {
			// A directory is created only when the budget has room for it, so a
			// refused walk creates nothing on disk.
			None if limits.entries == 0 => {
				over_budget = true;
				Err(io::Error::other(TOO_MANY_ENTRIES))
			}
			None => Ok(()),
			// A directory first met on the way to the name costs one entry, as a
			// header does, so one entry cannot create a deep tree for free.
			Some(dir) => {
				if state.record_implicit(dir, walked)? && !limits.take_entry() {
					over_budget = true;
					return Err(io::Error::other(TOO_MANY_ENTRIES));
				}
				Ok(())
			}
		});
		let (parent, name) = match found {
			Ok(parent_and_name) => parent_and_name,
			Err(_) if over_budget => {
				return Err(ComposeError::Build(TOO_MANY_ENTRIES.into()));
			}
			Err(error) => return Err(ComposeError::Io(error)),
		};
		let old_directory =
			entry.header().as_ustar().is_none() && entry.path_bytes().ends_with(b"/");
		if kind.is_dir() || (old_directory && !kind.is_symlink() && !kind.is_hard_link()) {
			let dir = parent.child(&name, true).map_err(ComposeError::Io)?;
			let mode = entry.header().mode().ok();
			if state
				.record_header(&dir, &path, mode)
				.map_err(ComposeError::Io)?
			{
				// The directory was charged when it was first met on the way to an
				// entry; this header is the entry that counts for it.
				limits.refund_entry();
			}
			if let Some(mode) = mode {
				// Owner access is needed until all descendant entries are complete.
				dir.chmod(mode | 0o700).map_err(ComposeError::Io)?;
			}
		} else if kind.is_symlink() || kind.is_hard_link() {
			let target = entry
				.link_name()
				.map_err(ComposeError::Io)?
				.ok_or_else(|| ComposeError::Build("cp: link entry has no target".into()))?;
			if target.as_os_str().is_empty() {
				return Err(ComposeError::Build(
					"cp: link entry has an empty target".into(),
				));
			}
			if kind.is_symlink() {
				state
					.forget_name(&parent, &name)
					.map_err(ComposeError::Io)?;
				parent.symlink(&name, &target).map_err(ComposeError::Io)?;
				if let Ok(mtime) = entry.header().mtime() {
					parent
						.symlink_time(&name, mtime)
						.map_err(ComposeError::Io)?;
				}
			} else {
				if target.is_absolute() {
					return Err(escape(&target));
				}
				let linked = parent
					.hardlink(
						&name,
						root,
						&archive_path(&target)?,
						entry.header().mode().ok(),
						&mut state,
					)
					.map_err(ComposeError::Io)?;
				if let Some(linked) = linked {
					apply_mode(&linked, entry.header())?;
				}
			}
		} else {
			// Match tar's POSIX fallback: unrecognized entry kinds are files.
			state
				.forget_name(&parent, &name)
				.map_err(ComposeError::Io)?;
			let output = fill_file(&parent, &name, |output| {
				if kind.is_gnu_sparse() {
					sparse::copy(&mut entry, output, &mut limits.sparse_bytes)
						.map_err(ComposeError::Io)
				} else {
					copy_entry(&mut entry, output)
				}
			})?;
			// The mode comes first, so a failure to set the time leaves the file with
			// its archive mode and not with the private creation mode.
			apply_mode(&output, entry.header())?;
			if let Ok(mtime) = entry.header().mtime() {
				let time = Timespec {
					tv_sec: mtime.max(1) as i64,
					tv_nsec: 0,
				};
				fs::futimens(
					&output,
					&Timestamps {
						last_access: time,
						last_modification: time,
					},
				)
				.map_err(|e| ComposeError::Io(e.into()))?;
			}
			state.record_file(&output).map_err(ComposeError::Io)?;
		}
	}
	Ok(state)
}

/// Create a regular file and fill it with `fill`. The file is private until the
/// caller applies the archive's mode. When `fill` returns an error, the file is
/// removed again, unless the name has since been given to another file; the
/// error of `fill` is returned either way. A process killed mid-copy leaves its
/// partial file behind.
fn fill_file(
	parent: &Directory,
	name: &std::ffi::OsStr,
	fill: impl FnOnce(&mut File) -> Result<()>,
) -> Result<File> {
	let mut output = parent.file(name).map_err(ComposeError::Io)?;
	if let Err(error) = fill(&mut output) {
		if let Err(cleanup) = parent.unlink_if_same(name, &output) {
			tracing::warn!(
				"cp: cannot remove the partial file {}: {cleanup}",
				name.to_string_lossy()
			);
		}
		return Err(error);
	}
	Ok(output)
}

fn copy_entry<R: Read>(entry: &mut tar::Entry<'_, R>, output: &mut File) -> Result<()> {
	let expected = entry.size();
	let copied = io::copy(entry, output).map_err(ComposeError::Io)?;
	if copied != expected {
		return Err(ComposeError::Io(io::Error::new(
			io::ErrorKind::UnexpectedEof,
			"cp: incomplete archive entry",
		)));
	}
	Ok(())
}

/// Set the sanitized archive mode on a file. A header whose mode cannot be read
/// leaves the file at its private creation mode, 0600.
fn apply_mode(output: &File, header: &tar::Header) -> Result<()> {
	if let Ok(mode) = header.mode() {
		directory::set_mode(output, mode).map_err(ComposeError::Io)?;
	}
	Ok(())
}

fn escape(path: &Path) -> ComposeError {
	ComposeError::Build(format!(
		"cp: refusing archive entry that escapes destination: {}",
		path.display()
	))
}

fn archive_path(path: &Path) -> Result<PathBuf> {
	let mut normalized = PathBuf::new();
	for component in path.components() {
		match component {
			Component::Normal(part) => normalized.push(part),
			Component::ParentDir | Component::Prefix(_) => return Err(escape(path)),
			Component::CurDir | Component::RootDir => {}
		}
	}
	if normalized.components().count() > MAX_PATH_COMPONENTS {
		return Err(ComposeError::Build(format!(
			"cp: archive entry path has more than {MAX_PATH_COMPONENTS} components"
		)));
	}
	Ok(normalized)
}

#[cfg(all(test, unix))]
#[path = "archive_tests.rs"]
mod tests;
