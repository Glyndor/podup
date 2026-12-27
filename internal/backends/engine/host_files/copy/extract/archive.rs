//! Tar extraction for `cp` and the destination-routing helpers.
//!
//! The pure, container-free half of `cp`'s container→host leg: it moves bytes
//! between a tar stream and the host filesystem and carries the security
//! hardening (the zip-slip guard, the extracted-mode sanitization, and the
//! docker/podman destination semantics). Kept synchronous so the guards can
//! be unit-tested without a container.
//!
//! The packing leg lives in [`super::super::pack::archive`]; this module only
//! owns the read-back and extraction paths.

use std::path::Path;

#[cfg(not(unix))]
use super::destination::{destination_metadata, destination_refusal};
use crate::error::{ComposeError, Result};

#[cfg(unix)]
pub(in crate::backends::engine::host_files::copy) use super::unix::extract_archive;

/// Extract an archive through a pinned directory, without following symlinks.
#[cfg(unix)]
pub fn extract_tar_guarded<R: std::io::Read>(src: R, dst_dir: &Path) -> Result<()> {
	let root = super::unix::directory::Directory::open_host(dst_dir).map_err(ComposeError::Io)?;
	super::unix::extract(src, &root)
}

/// Route a container archive to the host destination.
///
/// docker/podman `cp` semantics for a container→host extraction:
/// - `dst` is an existing directory: the archive is extracted into it (a source
///   directory lands under its own name).
/// - `dst` does not exist and the source is a single regular file: its
///   **content** is written to exactly `dst`; the daemon-supplied entry name is
///   ignored, so a hostile image cannot choose the on-host filename (e.g. drop a
///   `.bashrc`/`authorized_keys` into the destination directory).
/// - `dst` does not exist and the source is a directory: `dst` is created and the
///   source's *contents* are copied into it (matching `docker cp`).
#[cfg(not(unix))]
pub(in crate::backends::engine::host_files::copy) fn extract_archive(
	tar_bytes: &[u8],
	dst: &Path,
) -> Result<()> {
	// `symlink_metadata` rather than `is_dir` so a destination that is a
	// symlink is recognised as a symlink, not the directory it points at.
	// Following the symlink here would extract the archive into the wrong
	// place (the target directory) and, once `flatten_single_wrapper_dir`
	// runs over the extracted contents, move the target's files out of it
	// (#1736). Refuse before anything touches the filesystem. The refusal
	// covers every component of `dst`, not only the last: `symlink_metadata`
	// follows all the earlier ones (#1764).
	if let Some(refusal) = destination_refusal(dst) {
		return Err(refusal);
	}
	// `destination_metadata` follows a trusted root link whose target IS
	// the destination, so the same `podup cp svc:/x /tmp` the routing
	// branch accepts lands here as a directory too. Any other error
	// (including `NotFound` for a dangling trusted link) falls through to
	// the "not an existing directory" branch below.
	if let Ok(meta) = destination_metadata(dst) {
		if meta.is_dir() {
			super::windows_names::check_archive(tar_bytes, cfg!(windows))?;
			return extract_tar_guarded(tar_bytes, dst);
		}
	}
	// `dst` is not an existing directory.
	if !archive_contains_dir(tar_bytes)? {
		// A single regular file (or, defensively, a name-only archive). docker/podman
		// `cp` require the destination's parent to exist and refuse a trailing-slash
		// (directory) destination that does not exist, rather than auto-creating it.
		if has_trailing_separator(dst) {
			return Err(ComposeError::Copy(format!(
				"cp: no such directory: {}",
				dst.display()
			)));
		}
		if let Some(parent) = dst.parent() {
			if !parent.as_os_str().is_empty() && !parent.exists() {
				return Err(ComposeError::Copy(format!(
					"cp: no such directory: {}",
					parent.display()
				)));
			}
		}
		// The single entry's content is written to exactly `dst`;
		// `write_single_entry_to` still rejects a multi-entry archive here.
		return write_single_entry_to(tar_bytes, dst);
	}
	// Directory source. A destination that already exists as a non-directory is a
	// clear error (docker `cp` cannot copy a directory onto a file), rather than
	// letting `create_dir_all` surface a misleading "File exists".
	if dst.exists() {
		return Err(ComposeError::Copy(format!(
			"cp: cannot copy a directory onto the existing file {}",
			dst.display()
		)));
	}
	if let Some(parent) = dst.parent() {
		if !parent.as_os_str().is_empty() && !parent.exists() {
			return Err(ComposeError::Copy(format!(
				"cp: no such directory: {}",
				parent.display()
			)));
		}
	}
	// Directory source into a non-existent destination: create it and copy the
	// source's contents in. The libpod archive is tarred under the source's
	// basename, so extract through the zip-slip guard, then collapse that single
	// wrapper level to leave the contents directly under `dst`.
	super::windows_names::check_archive(tar_bytes, cfg!(windows))?;
	std::fs::create_dir_all(dst).map_err(ComposeError::Io)?;
	extract_tar_guarded(tar_bytes, dst)?;
	flatten_single_wrapper_dir(dst)
}

/// True when the destination path was written with a trailing path separator
/// (e.g. `./newdir/`), which `docker cp` treats as an explicit *directory*
/// destination; it must already exist.
pub(super) fn has_trailing_separator(p: &Path) -> bool {
	p.as_os_str()
		.to_string_lossy()
		.chars()
		.last()
		.is_some_and(std::path::is_separator)
}

/// True if any entry in `tar_bytes` is a directory, the signal that the source
/// of a container→host copy was a directory (libpod tars it under its basename),
/// as opposed to a single file.
pub(super) fn archive_contains_dir(tar_bytes: &[u8]) -> Result<bool> {
	let cursor = std::io::Cursor::new(tar_bytes);
	let mut archive = tar::Archive::new(cursor);
	for entry in archive.entries().map_err(ComposeError::Io)? {
		let entry = entry.map_err(ComposeError::Io)?;
		if entry.header().entry_type() == tar::EntryType::Directory {
			return Ok(true);
		}
	}
	Ok(false)
}

/// Lift the contents of a single wrapper directory up into `dst`.
///
/// The libpod archive for `cp container:/srcdir` is tarred under the source's
/// basename (`srcdir/...`). When that lands in a freshly-created `dst`, docker
/// puts the source's *contents* directly in `dst`, so collapse the lone wrapper
/// level. A no-op unless `dst` holds exactly one entry and it is a directory.
///
/// The directory check goes through `symlink_metadata` so a wrapper that is
/// a symlink is recognised as a symlink, not the directory it points at. A
/// compromised container can plant such an entry: following the symlink would
/// read the target's contents and rename them into `dst`, emptying an
/// out-of-archive directory (#1736). The wrapper is left in place.
#[cfg(not(unix))]
fn flatten_single_wrapper_dir(dst: &Path) -> Result<()> {
	let mut children: Vec<std::path::PathBuf> = std::fs::read_dir(dst)
		.map_err(ComposeError::Io)?
		.filter_map(|e| e.ok().map(|e| e.path()))
		.collect();
	if children.len() != 1 {
		return Ok(());
	}
	let wrapper = &children[0];
	if !std::fs::symlink_metadata(wrapper)
		.map(|m| m.is_dir())
		.unwrap_or(false)
	{
		return Ok(());
	}
	let wrapper = children.remove(0);
	for entry in std::fs::read_dir(&wrapper).map_err(ComposeError::Io)? {
		let from = entry.map_err(ComposeError::Io)?.path();
		let name = from
			.file_name()
			.ok_or_else(|| ComposeError::Build("cp: archive entry has no name".into()))?;
		std::fs::rename(&from, dst.join(name)).map_err(ComposeError::Io)?;
	}
	std::fs::remove_dir(&wrapper).map_err(ComposeError::Io)?;
	Ok(())
}

/// Extract a (plain, uncompressed) tar archive into `dst_dir`, refusing any
/// Rebuild the on-disk path `unpack_in` chose for an entry.
///
/// `unpack_in` keeps only [`Component::Normal`] parts (a leading `/` or a `..`
/// is dropped rather than honoured) so an entry named `/etc/passwd` lands at
/// `dst_dir/etc/passwd`. Reconstructing that path as `dst_dir.join(rel)` is
/// wrong in exactly that case: [`Path::join`] with an absolute path **discards
/// the base**, so the follow-up chmod would leave the destination and land on
/// the real host file: a hostile image could hand back an entry named
/// `/home/user/.ssh/id_ed25519` with mode 0o644 and have the copy loosen it.
/// Mirroring `unpack_in`'s own rule keeps the two in agreement.
///
/// Returns `None` when no normal component survives (`/`, `..`, `.`), which is
/// nothing to chmod.
#[cfg(any(test, not(unix)))]
fn unpacked_path(dst_dir: &Path, rel: &Path) -> Option<std::path::PathBuf> {
	let mut out = dst_dir.to_path_buf();
	let mut pushed = false;
	for component in rel.components() {
		if let std::path::Component::Normal(part) = component {
			out.push(part);
			pushed = true;
		}
	}
	pushed.then_some(out)
}

/// entry whose path would escape it (zip-slip) and stripping group/other-write
/// and setuid/setgid/sticky bits the (untrusted) container set on each entry.
///
/// Extract entry-by-entry rather than `archive.unpack`: a malicious or
/// compromised container can craft tar entries whose paths contain `..` or are
/// absolute, escaping `dst_dir` and overwriting host files. `unpack_in` refuses
/// such entries, returning `Ok(false)`; we turn that into a hard error so the
/// copy fails loudly instead of silently skipping data. Pure and synchronous so
/// the guard can be unit-tested without a container.
///
/// `pub fn` inside the crate-private `archive` module: the path through
/// `engine` (which is `pub(crate)`) keeps the function off the public API, and
/// the fuzz harness behind the `test-helpers` feature reaches it through
/// `crate::fuzz_api`.
#[cfg(not(unix))]
pub fn extract_tar_guarded<R: std::io::Read>(src: R, dst_dir: &Path) -> Result<()> {
	let mut created = Vec::new();
	let mut overwritten = Vec::new();
	extract_entries(src, dst_dir, &mut created, &mut overwritten)
		.map_err(|error| undo_created(&created, &overwritten, error))
}

/// Unpack every entry of `src` under `dst_dir`. Each path this makes that did
/// not exist before is pushed to `created`, parents before children, so that a
/// failure can take them back out. An existing file that a non-directory entry
/// replaces is pushed to `overwritten`: undo cannot restore it.
#[cfg(not(unix))]
fn extract_entries<R: std::io::Read>(
	src: R,
	dst_dir: &Path,
	created: &mut Vec<std::path::PathBuf>,
	overwritten: &mut Vec<std::path::PathBuf>,
) -> Result<()> {
	let mut archive = tar::Archive::new(src);
	let mut names = super::windows_names::NameCheck::new(cfg!(windows));
	for entry in archive.entries().map_err(ComposeError::Io)? {
		let mut entry = entry.map_err(ComposeError::Io)?;
		let path = entry.path().map_err(ComposeError::Io)?;
		names.check(&path).map_err(ComposeError::Copy)?;
		let rel = path.into_owned();
		note_missing(dst_dir, &rel, created);
		let entry_is_dir = entry.header().entry_type().is_dir();
		let target = dst_dir.join(&rel);
		let existing = target.symlink_metadata().ok().map(|m| m.is_dir());
		if is_overwritten(existing, entry_is_dir) {
			overwritten.push(target);
		}
		let mode = entry.header().mode().ok();
		if !entry.unpack_in(dst_dir).map_err(ComposeError::Io)? {
			let p = entry
				.path()
				.map(|p| p.display().to_string())
				.unwrap_or_else(|_| "<unprintable>".into());
			return Err(ComposeError::Build(format!(
				"cp: refusing archive entry that escapes destination: {p}"
			)));
		}
		match mode {
			Some(mode) => match unpacked_path(dst_dir, &rel) {
				Some(path) => sanitize_extracted_mode(&path, mode),
				None => {
					tracing::warn!("cp: entry with no usable path component; mode not sanitized")
				}
			},
			None => tracing::warn!("cp: unreadable entry mode; mode not sanitized"),
		}
	}
	Ok(())
}

/// Whether an entry replaces an existing file. `existing` is `Some(is_dir)` for
/// a path that is on disk, and `None` for one that is not.
#[cfg(any(not(unix), test))]
pub(super) const fn is_overwritten(existing: Option<bool>, entry_is_dir: bool) -> bool {
	matches!(existing, Some(false)) && !entry_is_dir
}

/// Record the parents of `rel` under `dst_dir`, and `rel` itself, that are not
/// on disk yet.
#[cfg(not(unix))]
fn note_missing(dst_dir: &Path, rel: &Path, created: &mut Vec<std::path::PathBuf>) {
	let mut path = dst_dir.to_path_buf();
	for component in rel.components() {
		if let std::path::Component::Normal(part) = component {
			path.push(part);
			if path.symlink_metadata().is_err() {
				created.push(path.clone());
			}
		}
	}
}

/// How a path this copy created is taken back out. On Windows a symbolic link to
/// a directory is removed only by `remove_dir`, so it is a directory here.
#[cfg(any(not(unix), test))]
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Removal {
	/// Removed with `remove_dir`.
	Dir,
	/// Removed with `remove_file`.
	File,
}

/// How to remove a path: `is_dir` and `is_symlink` describe the path itself,
/// `target_is_dir` what a symbolic link points at.
#[cfg(any(not(unix), test))]
pub(super) const fn removal_for(is_dir: bool, is_symlink: bool, target_is_dir: bool) -> Removal {
	if is_dir || (is_symlink && target_is_dir) {
		Removal::Dir
	} else {
		Removal::File
	}
}

/// The error an extraction reports once undo ran: what it created and could not
/// remove (`left`), and what it overwrote and cannot restore (`overwritten`).
#[cfg(any(not(unix), test))]
pub(super) fn undo_message(
	error: ComposeError,
	left: &[String],
	overwritten: &[String],
) -> ComposeError {
	if left.is_empty() && overwritten.is_empty() {
		return match error {
			ComposeError::Copy(text) => ComposeError::Copy(format!(
				"{text}; the entries written before it were removed"
			)),
			error => error,
		};
	}
	let text = if left.is_empty() {
		let shown = match error {
			ComposeError::Copy(text) => text,
			other => other.to_string(),
		};
		format!("{shown}; the entries it created were removed")
	} else {
		format!(
			"cp: {error}; these entries written by this copy could not be removed: {}",
			left.join(", ")
		)
	};
	if overwritten.is_empty() {
		ComposeError::Copy(text)
	} else {
		ComposeError::Copy(format!(
			"{text}; these existing files were overwritten and are not restored: {}",
			overwritten.join(", ")
		))
	}
}

/// Remove what an extraction created before it failed, children first, and
/// name what it overwrote, which undo cannot restore.
#[cfg(not(unix))]
fn undo_created(
	created: &[std::path::PathBuf],
	overwritten: &[std::path::PathBuf],
	error: ComposeError,
) -> ComposeError {
	let left: Vec<String> = created
		.iter()
		.rev()
		.filter(|path| {
			let removed = match std::fs::symlink_metadata(path) {
				Ok(meta) => {
					let target_is_dir = path.metadata().is_ok_and(|m| m.is_dir());
					match removal_for(meta.is_dir(), meta.file_type().is_symlink(), target_is_dir) {
						Removal::Dir => std::fs::remove_dir(path),
						Removal::File => std::fs::remove_file(path),
					}
				}
				Err(_) => Ok(()),
			};
			removed.is_err() && path.symlink_metadata().is_ok()
		})
		.map(|path| path.display().to_string())
		.collect();
	let overwritten: Vec<String> = overwritten
		.iter()
		.map(|p| p.display().to_string())
		.collect();
	undo_message(error, &left, &overwritten)
}

/// Write the single regular-file entry of `tar_bytes` to exactly `dst`,
/// honouring the user's destination filename rather than the daemon's. Errors
/// if the archive is empty, holds more than one entry, or the entry is not a
/// regular file (those cases only make sense against a directory destination).
#[cfg(not(unix))]
fn write_single_entry_to(tar_bytes: &[u8], dst: &Path) -> Result<()> {
	use std::io::Read;

	// The caller (`extract_archive`) has already validated that `dst`'s parent
	// directory exists; matching docker/podman `cp`, a missing parent is an error
	// rather than being auto-created here.

	let cursor = std::io::Cursor::new(tar_bytes);
	let mut archive = tar::Archive::new(cursor);
	let mut written = false;
	for entry in archive.entries().map_err(ComposeError::Io)? {
		let mut entry = entry.map_err(ComposeError::Io)?;
		if entry.header().entry_type() != tar::EntryType::Regular {
			return Err(ComposeError::Unsupported(format!(
				"cp: destination {} is not a directory but the source is not a single file",
				dst.display()
			)));
		}
		if written {
			return Err(ComposeError::Unsupported(format!(
				"cp: destination {} is not a directory but the source has multiple entries",
				dst.display()
			)));
		}
		let mode = entry.header().mode().ok();
		let mut buf = Vec::new();
		entry.read_to_end(&mut buf).map_err(ComposeError::Io)?;
		std::fs::write(dst, &buf).map_err(ComposeError::Io)?;
		if let Some(mode) = mode {
			sanitize_extracted_mode(dst, mode);
		}
		written = true;
	}
	if !written {
		return Err(ComposeError::Build(
			"cp: container archive was empty".into(),
		));
	}
	Ok(())
}

#[cfg(not(unix))]
fn sanitize_extracted_mode(_path: &Path, _mode: u32) {}

// ---------------------------------------------------------------------------
// Unit tests
// ---------------------------------------------------------------------------

#[cfg(test)]
#[path = "archive_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "archive_symlink_tests.rs"]
mod symlink_tests;
