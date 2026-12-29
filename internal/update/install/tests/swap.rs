#[cfg(unix)]
use super::super::swap::{give_to_owner, handover_owner, installed_owner};
use super::super::*;

/// A special bit on the target is never propagated onto the new binary.
///
/// `write_temp` copies the target's permissions so an install keeps whatever
/// mode the operator chose, and masks with `& 0o777` on the way. Without the
/// mask, a target that had been made setuid (by tampering, or by an
/// operator who did it on purpose once) would hand the freshly installed
/// podup the same bit, on a binary that has just been fetched over the
/// network. That is a privilege-escalation footgun, and it is the one
/// property of this function a test can actually observe.
///
/// The other three are window guards and cannot be reached in process: the
/// 0600 create mode is overwritten by this very copy before the function
/// returns, and `O_EXCL`/`O_NOFOLLOW` close a race between the unlink above
/// and the open. Their comments say so where they live.
#[cfg(unix)]
#[test]
fn write_temp_never_propagates_a_special_bit_from_the_target() {
	use std::os::unix::fs::PermissionsExt;
	let dir = tempfile::tempdir().unwrap();
	let target = dir.path().join("podup");
	std::fs::write(&target, b"old").unwrap();
	std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o4755)).unwrap();
	// Only meaningful if the filesystem kept the bit; some do not.
	let target_mode = std::fs::metadata(&target).unwrap().permissions().mode();
	if target_mode & 0o4000 == 0 {
		return;
	}
	let tmp = dir.path().join("podup.tmp");
	super::super::write_temp(&tmp, b"freshly downloaded", &target).unwrap();
	let mode = std::fs::metadata(&tmp).unwrap().permissions().mode();
	assert_eq!(
		mode & 0o7000,
		0,
		"a special bit rode from the target onto the new binary: {mode:o}"
	);
	assert_eq!(
		mode & 0o777,
		0o755,
		"the ordinary permission bits should still be carried over: {mode:o}"
	);
}

/// A root run that replaces a binary another account owns hands the staged file
/// and the update lock to that account, so the account can update later. Changing
/// owners needs root, so the test skips itself for any other user.
#[cfg(unix)]
#[test]
#[allow(unsafe_code)]
fn a_root_update_hands_the_install_and_its_lock_to_the_owner() {
	use std::os::unix::fs::{chown, MetadataExt};
	// SAFETY: geteuid takes no arguments and cannot fail.
	if unsafe { libc::geteuid() } != 0 {
		eprintln!("skipped: changing owners needs root");
		return;
	}
	const OWNER: u32 = 1000;
	let dir = tempfile::tempdir().unwrap();
	chown(dir.path(), Some(OWNER), Some(OWNER)).unwrap();
	let target = dir.path().join("podup");
	std::fs::write(&target, b"installed").unwrap();
	chown(&target, Some(OWNER), Some(OWNER)).unwrap();
	install_verified_at(&target, b"new", |_| Ok(()), |_| Ok(())).unwrap();
	let installed = std::fs::metadata(&target).unwrap();
	assert_eq!(
		(installed.uid(), installed.gid()),
		(OWNER, OWNER),
		"the replaced binary must stay with the account that owns it"
	);
	let lock = std::fs::metadata(super::super::lock::lock_path(&target)).unwrap();
	assert_eq!(
		lock.uid(),
		OWNER,
		"the update lock must belong to the account that owns the binary"
	);
}

/// An update run by the account that already owns the binary keeps that owner
/// for the new binary and for the update lock.
#[cfg(unix)]
#[test]
fn an_update_by_the_owner_leaves_the_owner_unchanged() {
	use std::os::unix::fs::MetadataExt;
	let dir = tempfile::tempdir().unwrap();
	let target = dir.path().join("podup");
	std::fs::write(&target, b"installed").unwrap();
	let before = std::fs::metadata(&target).unwrap();
	install_verified_at(&target, b"new", |_| Ok(()), |_| Ok(())).unwrap();
	let after = std::fs::metadata(&target).unwrap();
	assert_eq!((after.uid(), after.gid()), (before.uid(), before.gid()));
	let lock = std::fs::metadata(super::super::lock::lock_path(&target)).unwrap();
	assert_eq!(lock.uid(), before.uid());
}

/// The decision behind the hand-over, checked without root: only a root run hands
/// a file over, and only to an account that owns the installed binary.
#[cfg(unix)]
#[test]
fn a_root_run_hands_an_account_install_to_its_owner() {
	assert_eq!(handover_owner(0, Some((1000, 1000))), Some((1000, 1000)));
}

#[cfg(unix)]
#[test]
fn a_root_run_keeps_a_root_owned_install_root_owned() {
	assert_eq!(handover_owner(0, Some((0, 0))), None);
}

#[cfg(unix)]
#[test]
fn an_account_run_never_hands_a_file_over() {
	assert_eq!(handover_owner(1000, Some((1000, 1000))), None);
	assert_eq!(handover_owner(1000, Some((1001, 1001))), None);
}

#[cfg(unix)]
#[test]
fn a_fresh_install_has_no_owner_to_hand_over() {
	assert_eq!(handover_owner(0, None), None);
	let dir = tempfile::tempdir().unwrap();
	assert_eq!(installed_owner(&dir.path().join("podup")), None);
}

/// A binary moved aside on a filesystem without hard links has no file at its
/// path during the install, so its owner is read from the backup that holds it.
#[cfg(unix)]
#[test]
fn the_installed_owner_is_read_from_the_backup_when_the_target_is_moved_aside() {
	use std::os::unix::fs::MetadataExt;
	let dir = tempfile::tempdir().unwrap();
	let target = dir.path().join("podup");
	std::fs::write(&target, b"installed").unwrap();
	let owner = std::fs::metadata(&target).unwrap();
	std::fs::rename(&target, super::super::backup::backup_path(&target)).unwrap();
	assert_eq!(installed_owner(&target), Some((owner.uid(), owner.gid())));
}

/// A filesystem that refuses the hand-over (NFS with root_squash, an unmapped uid)
/// leaves the file with its creator and reports the refusal without an error.
/// Changing to another uid needs root, so the test skips itself as root.
#[cfg(unix)]
#[test]
#[allow(unsafe_code)]
fn a_refused_hand_over_leaves_the_file_with_its_creator() {
	use std::os::unix::fs::MetadataExt;
	// SAFETY: geteuid takes no arguments and cannot fail.
	if unsafe { libc::geteuid() } == 0 {
		eprintln!("skipped: root can give the file away");
		return;
	}
	let dir = tempfile::tempdir().unwrap();
	let path = dir.path().join("staged");
	let file = std::fs::File::create(&path).unwrap();
	let before = std::fs::metadata(&path).unwrap();
	let other = before.uid().wrapping_add(1);
	assert!(
		!give_to_owner(&file, other, before.gid()),
		"a refused hand-over must be reported as not handed over"
	);
	assert_eq!(std::fs::metadata(&path).unwrap().uid(), before.uid());
}

#[test]
fn rename_error_calls_out_permission_and_generic_cases() {
	let target = Path::new("/usr/local/bin/podup");
	// A permission error nudges the user toward elevation.
	let perm = rename_error(
		std::io::Error::from(std::io::ErrorKind::PermissionDenied),
		target,
	);
	match perm {
		ComposeError::Update(msg) => {
			assert!(msg.contains("permission denied"));
			assert!(msg.contains("sudo"));
		}
		_ => panic!("expected an Update error"),
	}
	// Any other error reports the underlying failure verbatim.
	let other = rename_error(std::io::Error::other("disk full"), target);
	match other {
		ComposeError::Update(msg) => {
			assert!(msg.contains("failed to install update"));
			assert!(msg.contains("disk full"));
		}
		_ => panic!("expected an Update error"),
	}
}

/// The Windows branch must not let a planted reparse point redirect the
/// verified bytes, which is the invariant `FILE_FLAG_OPEN_REPARSE_POINT`
/// buys. It is NOT that a pre-existing `tmp` is refused: both branches
/// unlink `tmp` first on purpose, so a leftover from an interrupted
/// update does not wedge every later one. An earlier version of this
/// test asserted the refusal and failed on the Windows runner for that
/// reason, which is the useful kind of failure: the assertion and the
/// code disagreed and the code was right.
///
/// Windows-only: the call sits behind `#[cfg(windows)]` and cannot be
/// exercised from a Linux host. `write_temp_never_propagates_a_special_bit_from_the_target`
/// pins the sibling shape for the Unix branch.
#[cfg(windows)]
#[test]
fn write_temp_lands_the_bytes_at_tmp_over_a_leftover_on_windows() {
	let dir = tempfile::tempdir().expect("tempdir");
	let target = dir.path().join("podup");
	std::fs::write(&target, b"old").expect("write target");
	// A leftover from an interrupted update. The contract is that it is
	// replaced, not that it wedges the update.
	let tmp = dir.path().join("podup.update-1234");
	std::fs::write(&tmp, b"planted leftover").expect("write tmp");
	write_temp(&tmp, b"verified bytes", &target).expect("write_temp must replace a leftover tmp");
	assert_eq!(
		std::fs::read(&tmp).expect("read tmp"),
		b"verified bytes",
		"the verified bytes must land at tmp, not the leftover"
	);
}

#[test]
fn a_rename_error_names_the_target_by_its_plain_path() {
	let target = Path::new(r"\\?\C:\Program Files\podup\podup.exe");
	for error in [
		std::io::Error::from(std::io::ErrorKind::PermissionDenied),
		std::io::Error::other("disk gone"),
	] {
		let text = rename_error(error, target).to_string();
		assert!(text.contains(r"C:\Program Files\podup\podup.exe"), "{text}");
		assert!(!text.contains(r"\\?\"), "{text}");
	}
}

/// Windows only: the open of the temp file is the step that names a path, and
/// a verbatim path cannot be opened on Unix without creating a file named with
/// backslashes in the working directory. The directory does not exist, so the
/// open fails and nothing is created.
#[cfg(windows)]
#[test]
fn a_failed_temp_write_names_the_temp_path_by_its_plain_form() {
	let tmp = Path::new(r"\\?\C:\podup-no-such-dir\podup.exe.new");
	let target = Path::new(r"\\?\C:\Program Files\podup\podup.exe");
	let text = write_temp(tmp, b"new", target)
		.expect_err("a temp file in a missing directory cannot be written")
		.to_string();
	assert!(
		text.contains(r"C:\podup-no-such-dir\podup.exe.new"),
		"{text}"
	);
	assert!(!text.contains(r"\\?\"), "{text}");
}
