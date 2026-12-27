//! A file reached through a link in one of its parent directories is not
//! packed: the sync checks every component of the path it is given, not only
//! the last one.

use super::*;

/// A file whose parent directory is a link to a directory outside the watched
/// tree is refused, and the file the link points at is never packed.
#[cfg(unix)]
#[test]
fn a_file_reached_through_a_linked_directory_is_refused() {
	let dir = tempdir().unwrap();
	let base = dir.path().canonicalize().unwrap();
	let tree = base.join("tree");
	let outside = base.join("outside");
	fs::create_dir(&tree).unwrap();
	fs::create_dir(&outside).unwrap();
	fs::write(outside.join("secret"), b"OUTSIDE-MARKER").unwrap();
	std::os::unix::fs::symlink(&outside, tree.join("link")).unwrap();

	let mut tar = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::default()));
	let mut sent = Vec::new();
	let result = build_sync_tar(
		&tree.join("link").join("secret"),
		Path::new("link/secret"),
		&mut tar,
		&mut sent,
		&|_| false,
	);
	assert!(
		result.is_err() || sent.is_empty(),
		"the sync packed a file reached through a linked directory: {sent:?}"
	);
}

/// A file in a directory that is not a link is packed under the name it was
/// given, as before.
#[cfg(unix)]
#[test]
fn a_file_in_a_plain_directory_is_still_packed() {
	let dir = tempdir().unwrap();
	let tree = dir.path().canonicalize().unwrap().join("tree");
	fs::create_dir_all(tree.join("sub")).unwrap();
	fs::write(tree.join("sub").join("app.conf"), b"CONF").unwrap();
	let (_, sent) = sync_to_gz_with_sent(
		&tree.join("sub").join("app.conf"),
		Path::new("sub/app.conf"),
		&|_| false,
	)
	.unwrap();
	assert!(
		sent.iter().any(|e| e.path() == "sub/app.conf"),
		"the file was not packed under its name: {sent:?}"
	);
}

/// A link that is the changed entry itself is packed as a link, not followed,
/// as before.
#[cfg(unix)]
#[test]
fn a_link_that_is_the_changed_entry_is_packed_as_a_link() {
	let dir = tempdir().unwrap();
	let tree = dir.path().canonicalize().unwrap().join("tree");
	fs::create_dir(&tree).unwrap();
	fs::write(tree.join("target.conf"), b"CONF").unwrap();
	std::os::unix::fs::symlink("target.conf", tree.join("app.conf")).unwrap();
	let (bytes, sent) =
		sync_to_gz_with_sent(&tree.join("app.conf"), Path::new("app.conf"), &|_| false).unwrap();
	assert!(
		tar_entries(&bytes).contains(&("app.conf".to_string(), "link")),
		"the link was not packed as a link: {sent:?}"
	);
}
