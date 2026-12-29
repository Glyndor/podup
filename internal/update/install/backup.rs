use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use crate::ComposeError;

/// The sibling that holds the previous binary during an update: the whole file
/// name of the target followed by a suffix only the updater writes. A copy the
/// operator keeps beside the binary under another name, such as `podup.old`, is
/// never the file the updater replaces or removes.
pub(crate) fn backup_path(target: &Path) -> PathBuf {
	let mut name = target
		.file_name()
		.unwrap_or_else(|| OsStr::new("podup"))
		.to_os_string();
	name.push(".podup-update-old");
	target.with_file_name(name)
}

/// Hard-link the current binary into the backup sibling so the swap and the
/// self-test can both find a recoverable copy of the previous binary.
///
/// On Windows the running `.exe` is `rename`d aside: a running executable
/// cannot be overwritten, and the swap moves the staged file over the
/// resulting empty path. On Unix the target stays in place: the staged
/// file is `rename`d over its inode atomically in `swap_into_place`, so
/// moving the target aside would only orphan the path between the link
/// and the swap. Keeping the target live is also what lets
/// `write_temp` read its permission bits before staging the new file
/// (`#1898`). The backup name is the same on every platform so one
/// cleanup pass covers both.
pub(crate) fn move_target_aside(target: &Path) -> crate::Result<PathBuf> {
	let backup = backup_path(target);
	if backup == *target {
		return Err(ComposeError::Update(format!(
			"refusing to clobber the target with a sibling of the same path: {}",
			crate::update::shown_text(&backup)
		)));
	}
	if !target.exists() {
		// Nothing is installed, so a leftover backup may be the only copy of the
		// previous binary. A regular file is put back as the installed binary and
		// kept as the rollback copy; anything else is left where it is.
		if std::fs::symlink_metadata(&backup).is_ok_and(|m| m.is_file()) {
			std::fs::rename(&backup, target).map_err(|e| {
				ComposeError::Update(format!(
					"cannot put the previous binary back ({} -> {}): {e}",
					crate::update::shown_text(&backup),
					crate::update::shown_text(target)
				))
			})?;
			std::fs::hard_link(target, &backup).map_err(|e| {
				ComposeError::Update(format!(
					"cannot keep a rollback copy of the previous binary ({} -> {}): {e}",
					crate::update::shown_text(target),
					crate::update::shown_text(&backup)
				))
			})?;
		}
		return Ok(backup);
	}
	// Drop any stale leftover from a prior interrupted install. The
	// updater's next-run cleanup covers this too, but doing it here keeps
	// the rename atomic from the caller's perspective.
	if let Err(e) = std::fs::remove_file(&backup) {
		// ENOENT is fine; anything else is worth surfacing.
		if e.kind() != std::io::ErrorKind::NotFound {
			return Err(ComposeError::Update(format!(
				"cannot remove stale backup {}: {e}",
				crate::update::shown_text(&backup)
			)));
		}
	}
	#[cfg(windows)]
	{
		std::fs::rename(target, &backup).map_err(|e| {
			ComposeError::Update(format!(
				"cannot move the current binary aside before the swap ({} -> {}): {e}",
				crate::update::shown_text(&target),
				crate::update::shown_text(&backup)
			))
		})?;
	}
	#[cfg(not(windows))]
	{
		// A hard link keeps the ORIGINAL inode at the backup (mode, owner, xattrs,
		// ACLs, capabilities all intact), needs no read permission, and `link(2)`
		// never follows a symlink at the new path: it fails with EEXIST instead.
		// Nothing writes the target in place (the staged file is renamed over
		// it), so the two names only share an inode until that rename.
		if std::fs::hard_link(target, &backup).is_err() {
			// A filesystem without hard links: fall back to the rename this
			// function always did. The target is then absent until the swap.
			std::fs::rename(target, &backup).map_err(|e| {
				ComposeError::Update(format!(
					"cannot move the current binary aside before the swap ({} -> {}): {e}",
					crate::update::shown_text(target),
					crate::update::shown_text(&backup)
				))
			})?;
		}
	}
	Ok(backup)
}

/// Restore the required backup sibling back onto `target`.
/// A missing backup is a rollback failure, never a successful restoration.
pub(crate) fn restore_from_backup(target: &Path, backup: &Path) -> crate::Result<()> {
	#[cfg(unix)]
	{
		use std::os::unix::fs::MetadataExt;
		// Renaming a hard link onto its own inode is a no-op that would leave the backup behind.
		let same_file = match (
			std::fs::symlink_metadata(backup),
			std::fs::symlink_metadata(target),
		) {
			(Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
			_ => false,
		};
		if same_file {
			std::fs::remove_file(backup).map_err(|e| {
				ComposeError::Update(format!(
					"failed to remove the unused backup {}: {e}",
					crate::update::shown_text(backup)
				))
			})?;
			return Ok(());
		}
	}
	std::fs::rename(backup, target).map_err(|e| {
		ComposeError::Update(format!(
			"failed to roll back to the previous binary from {}: {e}",
			crate::update::shown_text(backup)
		))
	})
}
/// Best-effort removal of a backup [`swap_into_place`](super::swap_into_place) could not delete
/// immediately because the old process still held the file open. Call once at
/// the start of every updater run ([`crate::update::run`]), under the same
/// exclusion as installation. Skip cleanup while another transaction owns
/// the backup. Silently does nothing if there is no leftover or removal fails.
#[cfg(windows)]
pub(crate) fn cleanup_stale_backup() {
	if let Ok(exe) = std::env::current_exe() {
		// A different updater may still need its backup for rollback.
		if let Ok(_lock) = super::lock::acquire(&exe) {
			let _ = std::fs::remove_file(backup_path(&exe));
		}
	}
}
