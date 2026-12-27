use super::*;

// --- symlink-to-directory at the top level -------------------------------

/// A symlink that points at a directory outside the watched rule must be
/// stored as a link, not as the contents of its target. `is_dir` followed
/// the link and walked the target directory; the fix uses `symlink_metadata`
/// so the link shape is what reaches the container (#1985).
#[cfg(unix)]
#[test]
fn sync_tar_symlink_to_directory_outside_rule_packs_the_link_only() {
	let dir = tempdir().unwrap();
	let outside = dir.path().join("outside");
	fs::create_dir(&outside).unwrap();
	fs::write(outside.join("secret.txt"), b"do not leak this").unwrap();

	let rule = dir.path().join("rule");
	fs::create_dir(&rule).unwrap();
	let link = rule.join("link");
	std::os::unix::fs::symlink("../outside", &link).unwrap();

	let bytes = sync_to_gz(&link, Path::new("link")).unwrap();
	let entries = tar_entries(&bytes);
	assert_eq!(
		entries,
		vec![("link".into(), "link")],
		"expected exactly one link entry named `link`, got {entries:?}"
	);
	assert_eq!(
		tar_link_target(&bytes, "link").as_deref(),
		Some("../outside"),
		"link target must be preserved verbatim"
	);
	// Defence in depth: no file named `link/secret.txt` slipped through.
	let names = tar_entry_paths(&bytes);
	assert!(
		!names.iter().any(|n| n.starts_with("link/")),
		"the link must not be unpacked into its target, got {names:?}"
	);
}

/// A changed file reached through a link in a parent directory is refused, and the
/// message names the path that was changed, not only the reason.
#[cfg(unix)]
#[test]
fn a_changed_file_reached_through_a_link_names_its_path() {
	let dir = tempdir().unwrap();
	let outside = dir.path().join("outside");
	fs::create_dir(&outside).unwrap();
	fs::write(outside.join("file.txt"), b"x").unwrap();

	let rule = dir.path().join("rule");
	fs::create_dir(&rule).unwrap();
	std::os::unix::fs::symlink("../outside", rule.join("linkdir")).unwrap();

	// The path is handed over as it is: the helper that resolves the parent would
	// remove the link this test needs.
	let changed = rule.join("linkdir").join("file.txt");
	let mut tar = tar::Builder::new(Vec::new());
	let mut sent = Vec::new();
	let err = build_sync_tar(
		&changed,
		Path::new("file.txt"),
		&mut tar,
		&mut sent,
		&|_| false,
	)
	.expect_err("a link parent is refused");
	assert!(
		err.to_string().contains(&changed.display().to_string()),
		"the message does not name {}: {err}",
		changed.display()
	);
}

/// A link whose target is not UTF-8 is refused, and no entry is recorded for it.
#[cfg(unix)]
#[test]
fn a_symlink_whose_target_is_not_utf8_is_refused_and_recorded_nowhere() {
	use std::ffi::OsStr;
	use std::os::unix::ffi::OsStrExt;
	let dir = tempdir().unwrap();
	// On macOS the temporary directory sits under a link, which the sync refuses.
	let link = dir.path().canonicalize().unwrap().join("l");
	std::os::unix::fs::symlink(OsStr::from_bytes(b"\xff"), &link).unwrap();
	let mut tar = tar::Builder::new(Vec::new());
	let mut sent = Vec::new();
	let err = build_sync_tar(&link, Path::new("l"), &mut tar, &mut sent, &|_| false)
		.expect_err("a link with a non-UTF-8 target must be refused");
	assert!(
		err.to_string().contains("symlink link name is not UTF-8"),
		"{err}"
	);
	assert!(sent.is_empty(), "an entry was recorded: {}", sent.len());
	// `into_inner` always writes the end-of-archive blocks, so the check counts entries.
	let written = tar.into_inner().unwrap();
	let entries = tar::Archive::new(written.as_slice())
		.entries()
		.unwrap()
		.count();
	assert_eq!(entries, 0, "the archive holds {entries} entries");
}
