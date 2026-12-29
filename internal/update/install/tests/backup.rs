use super::super::backup::backup_path;
use super::super::*;

/// `move_target_aside` always leaves a recoverable backup sibling on disk so
/// the self-test can roll back if it fails. On Unix the target itself is
/// also expected to still be in place (the swap renames the staged file over
/// its inode atomically): moving it aside would orphan the path between the
/// snapshot and the swap, and `write_temp` reads its permission bits from the
/// live target (`#1898`). On Windows a running `.exe` cannot be overwritten,
/// so it has to be moved aside by `move_target_aside` instead.
#[test]
fn move_target_aside_leaves_the_old_binary_on_disk_for_rollback() {
	let dir = tempfile::tempdir().unwrap();
	let target = dir.path().join("podup");
	std::fs::write(&target, b"the previous binary").unwrap();
	let backup = move_target_aside(&target).expect("the move-aside must succeed");
	assert!(
		backup.exists(),
		"the backup sibling must exist after the swap window, for the self-test to roll back to"
	);
	assert_eq!(
		std::fs::read(&backup).unwrap(),
		b"the previous binary",
		"the backup must hold the bytes that were at the target before the swap"
	);
	#[cfg(not(windows))]
	{
		assert!(
			target.exists(),
			"on Unix the target stays in place so write_temp can read its mode (`#1898`)"
		);
		assert_eq!(
			std::fs::read(&target).unwrap(),
			b"the previous binary",
			"the target must still hold the pre-swap bytes on Unix"
		);
	}
	#[cfg(windows)]
	assert!(
		!target.exists(),
		"on Windows the running .exe must be moved aside, not left in place"
	);
}

/// #1360 (L5): once the self-test passes, the backup sibling is no longer
/// needed and is reaped. `install_binary` does this directly, but the
/// behaviour here is the assertion that the helper functions are composed
/// correctly: `move_target_aside` + `restore_from_backup` round-trips the
/// original bytes through the backup path.
#[test]
fn restore_from_backup_round_trips_the_old_binary() {
	let dir = tempfile::tempdir().unwrap();
	let target = dir.path().join("podup");
	std::fs::write(&target, b"the previous binary").unwrap();
	let backup = move_target_aside(&target).expect("the move-aside must succeed");
	// Pretend the swap installed a new binary. The rollback path is now
	// the user's safety net.
	// The swap is a rename in production, never an in-place write.
	install_at(&target, b"the new binary (failing self-test)").unwrap();
	restore_from_backup(&target, &backup).expect("the rollback must succeed");
	assert_eq!(
		std::fs::read(&target).unwrap(),
		b"the previous binary",
		"the rollback must put the previous binary back at the target"
	);
	assert!(
		!backup.exists(),
		"the backup sibling is consumed by the rollback"
	);
}

/// No previous file means no backup; a caller requiring rollback must fail.
#[test]
fn move_target_aside_is_a_no_op_when_the_target_does_not_exist() {
	let dir = tempfile::tempdir().unwrap();
	let target = dir.path().join("podup");
	// No target to begin with, so the move-aside must still return a
	// backup path (the caller always has a place to roll back to / from).
	let backup = move_target_aside(&target).expect("the move-aside must succeed");
	assert!(
		!backup.exists(),
		"no backup is created when there was no target"
	);
	assert!(!target.exists(), "a non-existent target stays non-existent");
	assert!(restore_from_backup(&target, &backup).is_err());
}

#[test]
fn a_missing_backup_does_not_claim_to_restore_the_previous_binary() {
	let dir = tempfile::tempdir().unwrap();
	let target = dir.path().join("podup");
	std::fs::write(&target, b"failed update").unwrap();
	let err = restore_from_backup(&target, &backup_path(&target)).unwrap_err();
	assert!(err.to_string().contains("roll back"), "{err}");
	assert_eq!(std::fs::read(&target).unwrap(), b"failed update");
}

/// The Unix backup is a hard link of the original: the inode survives at
/// the backup until the swap renames the staged file over `target`. Reading the
/// previous bytes from the backup after the swap is what the rollback relies on
/// in `install_binary`, and it depends on the inode, not a copy of it.
#[cfg(unix)]
#[test]
fn the_backup_is_the_original_inode_until_the_swap() {
	use std::os::unix::fs::MetadataExt;
	let dir = tempfile::tempdir().expect("tempdir");
	let target = dir.path().join("podup");
	std::fs::write(&target, b"old").expect("write target");
	let before = std::fs::metadata(&target).expect("metadata target").ino();
	let backup = move_target_aside(&target).expect("the move-aside must succeed");
	assert_eq!(
		std::fs::metadata(&backup).expect("metadata backup").ino(),
		before,
		"the backup must hold the original inode on disk"
	);
	assert_eq!(
		std::fs::metadata(&target).expect("metadata target").ino(),
		before,
		"the target and the backup are the same inode until the swap"
	);
	install_at(&target, b"new").expect("the install must succeed");
	assert_eq!(
		std::fs::metadata(&backup).expect("metadata backup").ino(),
		before,
		"the original file must still be reachable at the backup path after the swap"
	);
	assert_ne!(
		std::fs::metadata(&target).expect("metadata target").ino(),
		before,
		"the staged file must have replaced the target's inode"
	);
	assert_eq!(
		std::fs::read(&backup).expect("read backup"),
		b"old",
		"the rollback must be able to read the original bytes"
	);
	assert_eq!(
		std::fs::read(&target).expect("read target"),
		b"new",
		"the swap must put the new bytes at the target"
	);
}

/// A mode-0111 binary (executable, not readable) can still self-update:
/// `hard_link(2)` only needs execute permission, `rename(2)` only needs
/// write permission on the directory, and the staged swap renames the new
/// file into the target's place. `fs::copy` would have failed because it
/// needs to read the source. Root bypasses the read check, so the test
/// skips itself there: it would prove nothing on an EUID of 0.
#[cfg(unix)]
#[test]
#[allow(unsafe_code)]
fn an_execute_only_binary_can_still_be_updated() {
	use std::os::unix::fs::PermissionsExt;
	// SAFETY: geteuid takes no arguments and cannot fail.
	if unsafe { libc::geteuid() } == 0 {
		eprintln!("skipped: root can read a 0111 file");
		return;
	}
	let dir = tempfile::tempdir().expect("tempdir");
	let target = dir.path().join("podup");
	std::fs::write(&target, b"old").expect("write target");
	std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o111)).expect("set mode");
	let backup = move_target_aside(&target).expect("the move-aside must succeed on a 0111 binary");
	install_at(&target, b"new").expect("the install must succeed on a 0111 binary");
	assert_eq!(
		std::fs::metadata(&target)
			.expect("metadata target")
			.permissions()
			.mode()
			& 0o7777,
		0o111,
		"the operator's mode must survive the update"
	);
	// Restore readable modes so the test can compare bytes; rolling back
	// the *real* swap would not change them, but a future chmod-safety
	// test would.
	std::fs::set_permissions(&backup, std::fs::Permissions::from_mode(0o644)).expect("backup mode");
	std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o644)).expect("target mode");
	assert_eq!(
		std::fs::read(&target).expect("read target"),
		b"new",
		"the swap must put the new bytes at the target"
	);
	assert_eq!(
		std::fs::read(&backup).expect("read backup"),
		b"old",
		"the backup must still hold the pre-swap bytes"
	);
}

/// If staging fails before `swap_into_place`, `install_binary` calls
/// `restore_from_backup`. When the swap never happened, target and backup
/// still point at the same inode (the hard link), so renaming the backup
/// onto the target would be a no-op and leave the backup behind. The rollback
/// path detects that and drops the backup instead, leaving the original
/// file in place.
#[cfg(unix)]
#[test]
fn a_failure_before_the_swap_leaves_the_original_file_in_place() {
	use std::os::unix::fs::MetadataExt;
	let dir = tempfile::tempdir().expect("tempdir");
	let target = dir.path().join("podup");
	std::fs::write(&target, b"old").expect("write target");
	let before = std::fs::metadata(&target).expect("metadata target").ino();
	let backup = move_target_aside(&target).expect("the move-aside must succeed");
	// No `install_at` between the link and the rollback - mimics the
	// `install_binary` failure path when `install_at` errors out.
	restore_from_backup(&target, &backup).expect("the rollback must succeed");
	assert_eq!(
		std::fs::metadata(&target).expect("metadata target").ino(),
		before,
		"the original inode must still be at the target"
	);
	assert_eq!(
		std::fs::read(&target).expect("read target"),
		b"old",
		"the target must still hold the original bytes"
	);
	assert!(!backup.exists(), "the unused backup must be reaped");
}

#[cfg(windows)]
#[test]
fn cleanup_stale_backup_removes_a_leftover_backup() {
	// Simulates the case swap_into_place leaves behind: a backup sibling of
	// the running executable that its own best-effort delete could not
	// remove because the old process still held it open. The next updater
	// run calls this once nothing holds the file anymore, and it must go.
	let exe = std::env::current_exe().unwrap();
	let backup = backup_path(&exe);
	std::fs::write(&backup, b"leftover backup").unwrap();
	cleanup_stale_backup();
	assert!(!backup.exists(), "the stale backup must be removed");
}

#[cfg(windows)]
#[test]
fn cleanup_stale_backup_is_a_no_op_without_a_leftover() {
	// No backup file present is the common case (a normal run, or a
	// platform that never took the Windows swap path) - must not error.
	let exe = std::env::current_exe().unwrap();
	let backup = backup_path(&exe);
	let _ = std::fs::remove_file(&backup);
	cleanup_stale_backup();
	assert!(!backup.exists());
}

/// The backup name is the whole file name plus the suffix, so a target with its
/// own extension keeps it and no operator copy named `<stem>.old` is the backup.
#[test]
fn backup_path_appends_the_suffix_to_the_whole_name() {
	assert_eq!(
		backup_path(std::path::Path::new("/opt/podup.exe")),
		std::path::Path::new("/opt/podup.exe.podup-update-old")
	);
	assert_eq!(
		backup_path(std::path::Path::new("/opt/podup")),
		std::path::Path::new("/opt/podup.podup-update-old")
	);
}

/// With nothing installed, a leftover backup is the only copy of the previous
/// binary: it is put back as the installed binary and kept as the rollback copy.
#[test]
fn a_stale_backup_is_put_back_when_nothing_is_installed() {
	let dir = tempfile::tempdir().unwrap();
	let target = dir.path().join("podup");
	let backup = backup_path(&target);
	std::fs::write(&backup, b"previous binary").unwrap();
	let returned = move_target_aside(&target).expect("the move-aside must succeed");
	assert_eq!(returned, backup);
	assert_eq!(
		std::fs::read(&target).unwrap(),
		b"previous binary",
		"the previous binary must be installed again"
	);
	assert_eq!(
		std::fs::read(&backup).unwrap(),
		b"previous binary",
		"the rollback copy must be kept"
	);
}

/// A leftover backup next to an installed binary is replaced by the installed
/// bytes, so the rollback copy is the binary the update replaces.
#[test]
fn a_stale_backup_is_replaced_by_the_installed_binary() {
	let dir = tempfile::tempdir().unwrap();
	let target = dir.path().join("podup");
	let backup = backup_path(&target);
	std::fs::write(&target, b"old").unwrap();
	std::fs::write(&backup, b"stale").unwrap();
	let returned = move_target_aside(&target).expect("the move-aside must succeed");
	assert_eq!(
		std::fs::read(&returned).unwrap(),
		b"old",
		"the rollback copy must hold the installed binary, not the stale leftover"
	);
}

/// A link planted at the backup name is removed rather than followed: the file it
/// points at is left alone, and the backup is a regular copy of the installed binary.
#[cfg(unix)]
#[test]
fn a_link_planted_at_the_backup_name_is_not_followed() {
	let dir = tempfile::tempdir().unwrap();
	let target = dir.path().join("podup");
	let victim = dir.path().join("victim");
	std::fs::write(&target, b"old").unwrap();
	std::fs::write(&victim, b"precious").unwrap();
	std::os::unix::fs::symlink(&victim, backup_path(&target)).unwrap();
	let backup = move_target_aside(&target).expect("the move-aside must succeed");
	assert_eq!(
		std::fs::read(&victim).unwrap(),
		b"precious",
		"the file the planted link points at must be untouched"
	);
	assert!(
		std::fs::symlink_metadata(&backup).unwrap().is_file(),
		"the backup must be a regular file, not the planted link"
	);
	assert_eq!(std::fs::read(&backup).unwrap(), b"old");
}

/// With the target absent, a backup name that holds a link is left where it is:
/// the call succeeds, nothing is put back over the target, and the link is not
/// followed or moved.
#[cfg(unix)]
#[test]
fn an_absent_target_leaves_a_linked_backup_name_where_it_is() {
	let dir = tempfile::tempdir().unwrap();
	let target = dir.path().join("podup");
	let elsewhere = dir.path().join("elsewhere");
	std::fs::write(&elsewhere, b"other").unwrap();
	let backup = backup_path(&target);
	std::os::unix::fs::symlink(&elsewhere, &backup).unwrap();
	let returned = move_target_aside(&target).expect("an absent target is not an error");
	assert_eq!(returned, backup);
	assert!(
		std::fs::symlink_metadata(&target).is_err(),
		"the target must stay absent"
	);
	assert!(
		std::fs::symlink_metadata(&backup)
			.unwrap()
			.file_type()
			.is_symlink(),
		"the link must be left where it was"
	);
	assert_eq!(std::fs::read_link(&backup).unwrap(), elsewhere);
	assert_eq!(std::fs::read(&elsewhere).unwrap(), b"other");
}

/// The same with a directory at the backup name: it is not a file to put back,
/// so the target stays absent and the directory is left alone.
#[cfg(unix)]
#[test]
fn an_absent_target_leaves_a_directory_at_the_backup_name_alone() {
	let dir = tempfile::tempdir().unwrap();
	let target = dir.path().join("podup");
	let backup = backup_path(&target);
	std::fs::create_dir(&backup).unwrap();
	std::fs::write(backup.join("keep"), b"kept").unwrap();
	let returned = move_target_aside(&target).expect("an absent target is not an error");
	assert_eq!(returned, backup);
	assert!(
		std::fs::symlink_metadata(&target).is_err(),
		"the target must stay absent"
	);
	assert!(backup.is_dir(), "the directory must be left where it was");
	assert_eq!(std::fs::read(backup.join("keep")).unwrap(), b"kept");
}

#[test]
fn a_failed_rollback_names_the_backup_by_its_plain_path() {
	let dir = tempfile::tempdir().unwrap();
	let target = dir.path().join("podup");
	let backup = Path::new(r"\\?\C:\podup-no-such.podup-update-old");
	let text = restore_from_backup(&target, backup)
		.expect_err("a backup that does not exist cannot be restored")
		.to_string();
	assert!(
		text.contains(r"C:\podup-no-such.podup-update-old"),
		"{text}"
	);
	assert!(!text.contains(r"\\?\"), "{text}");
}
