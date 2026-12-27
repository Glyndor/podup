//! Descriptor invariants independent of the container transport.

use std::ffi::OsStr;
use std::os::unix::fs::{symlink, MetadataExt};
use std::path::Path;

use super::{Directory, ExtractionState};

#[cfg(unix)]
#[test]
fn child_open_refuses_a_replacement_symlink() {
	let tmp = tempfile::tempdir().unwrap();
	let outside = tempfile::tempdir().unwrap();
	let root = Directory::open_host(tmp.path()).unwrap();
	symlink(outside.path(), tmp.path().join("child")).unwrap();
	assert!(root.child(OsStr::new("child"), false).is_err());
	assert!(root.child(OsStr::new("child"), true).is_err());
	assert_eq!(std::fs::read_dir(outside.path()).unwrap().count(), 0);
}

#[cfg(unix)]
#[test]
fn flatten_uses_the_opened_wrapper_after_its_name_changes() {
	let tmp = tempfile::tempdir().unwrap();
	let dst = tmp.path().join("dest");
	let outside = tmp.path().join("outside");
	let moved = tmp.path().join("original");
	std::fs::create_dir_all(dst.join("wrapper")).unwrap();
	std::fs::create_dir(&outside).unwrap();
	std::fs::write(dst.join("wrapper/copied"), b"copied").unwrap();
	std::fs::write(outside.join("private"), b"private").unwrap();
	let root = Directory::open_host(&dst).unwrap();
	// The wrapper is already open when the namespace changes. Renames must
	// use that descriptor; removing the replacement link as a dir must fail.
	let result = root.flatten_after_open(|| {
		std::fs::rename(dst.join("wrapper"), &moved).unwrap();
		symlink(&outside, dst.join("wrapper")).unwrap();
	});
	assert!(result.is_err());
	assert_eq!(std::fs::read(outside.join("private")).unwrap(), b"private");
	assert_eq!(std::fs::read(dst.join("copied")).unwrap(), b"copied");
	assert!(!dst.join("private").exists());
}

#[cfg(unix)]
#[test]
fn file_creation_replaces_a_symlink_without_changing_its_target() {
	use std::io::Write;
	let tmp = tempfile::tempdir().unwrap();
	let outside = tmp.path().join("outside");
	std::fs::write(&outside, b"private").unwrap();
	symlink(&outside, tmp.path().join("file")).unwrap();
	let root = Directory::open_host(tmp.path()).unwrap();
	root.file(OsStr::new("file"))
		.unwrap()
		.write_all(b"copied")
		.unwrap();
	assert_eq!(std::fs::read(&outside).unwrap(), b"private");
	assert_eq!(std::fs::read(tmp.path().join("file")).unwrap(), b"copied");
}

#[cfg(unix)]
#[test]
fn directory_chmod_uses_the_pinned_inode_without_read_permission() {
	use std::os::unix::fs::PermissionsExt;
	let tmp = tempfile::tempdir().unwrap();
	let path = tmp.path().join("dir");
	std::fs::create_dir(&path).unwrap();
	let pinned = Directory::open_host(&path).unwrap();
	std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o111)).unwrap();
	pinned.chmod(0o755).unwrap();
	assert_eq!(
		std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
		0o755
	);
}

/// The file a name holds is forgotten when that name is unlinked, so that a
/// hard link to it is refused like any file this extraction did not create.
#[cfg(unix)]
#[test]
fn an_unlinked_name_forgets_the_file_it_named() {
	let tmp = tempfile::tempdir().unwrap();
	let root = Directory::open_host(tmp.path()).unwrap();
	let mut state = ExtractionState::default();
	let created = root.file(OsStr::new("a")).unwrap();
	state.record_file(&created).unwrap();
	drop(created);
	state.forget_name(&root, OsStr::new("a")).unwrap();
	root.unlink(OsStr::new("a")).unwrap();
	// The name is taken again by a file this extraction did not create. Its
	// number may be the one just freed, so only the forgotten identity refuses it.
	std::fs::write(tmp.path().join("a"), b"x").unwrap();
	let error = root
		.hardlink(OsStr::new("b"), &root, Path::new("a"), None, &mut state)
		.unwrap_err();
	assert!(
		error.to_string().contains("not created by this extraction"),
		"{error}"
	);
}

/// A file that another name still holds keeps its identity when one name of it
/// is unlinked: its number is not freed, so a hard link to the other name works.
#[cfg(unix)]
#[test]
fn a_file_another_name_still_holds_keeps_its_identity() {
	let tmp = tempfile::tempdir().unwrap();
	let root = Directory::open_host(tmp.path()).unwrap();
	let mut state = ExtractionState::default();
	let created = root.file(OsStr::new("a")).unwrap();
	state.record_file(&created).unwrap();
	drop(created);
	std::fs::hard_link(tmp.path().join("a"), tmp.path().join("c")).unwrap();
	state.forget_name(&root, OsStr::new("a")).unwrap();
	let linked = root
		.hardlink(OsStr::new("b"), &root, Path::new("c"), None, &mut state)
		.unwrap();
	assert!(linked.is_none());
	let original = std::fs::metadata(tmp.path().join("c")).unwrap();
	let copy = std::fs::metadata(tmp.path().join("b")).unwrap();
	assert_eq!(original.ino(), copy.ino());
}

/// A directory replaced before its mode is set is left alone: the mode the
/// archive gave belongs to the directory that was recorded, not to a new one
/// created under the same name.
#[cfg(unix)]
#[test]
fn a_directory_replaced_before_its_mode_is_set_is_not_chmodded() {
	use std::os::unix::fs::PermissionsExt;
	let tmp = tempfile::tempdir().unwrap();
	let root = Directory::open_host(tmp.path()).unwrap();
	let recorded = tmp.path().join("d");
	std::fs::create_dir(&recorded).unwrap();
	let d = root.child(OsStr::new("d"), false).unwrap();
	let mut state = ExtractionState::default();
	state
		.record_header(&d, Path::new("d"), Some(0o755))
		.unwrap();
	// The recorded directory is renamed, not removed, so the new one cannot
	// take over its inode number.
	std::fs::rename(&recorded, tmp.path().join("old")).unwrap();
	std::fs::create_dir(&recorded).unwrap();
	std::fs::set_permissions(&recorded, std::fs::Permissions::from_mode(0o700)).unwrap();
	assert!(state.finish_directory_modes(&root, None).is_err());
	assert_eq!(
		std::fs::metadata(&recorded).unwrap().permissions().mode() & 0o777,
		0o700
	);
}

/// A link to a directory that the user created is not followed when the
/// destination is opened.
#[cfg(unix)]
#[test]
fn open_host_does_not_follow_a_user_owned_link() {
	let tmp = tempfile::tempdir().unwrap();
	let real = tmp.path().join("real");
	std::fs::create_dir(&real).unwrap();
	symlink(&real, tmp.path().join("link")).unwrap();
	assert!(Directory::open_host(&tmp.path().join("link")).is_err());
}
