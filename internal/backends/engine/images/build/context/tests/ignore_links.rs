use super::*;

/// The ignore file is a link inside the context: its rules are the ones the
/// build applies, so the file it points to must be read rather than skipped.
#[cfg(unix)]
#[test]
fn a_dockerignore_link_inside_the_context_is_read_for_the_build() {
	let dir = tempdir().unwrap();
	fs::write(dir.path().join(".env"), b"PRIVATE-MARKER").unwrap();
	fs::write(dir.path().join("ignore.shared"), b".env\n").unwrap();
	std::os::unix::fs::symlink("ignore.shared", dir.path().join(".dockerignore")).unwrap();

	let (gz, _) =
		build_context_tar_with_inline(dir.path(), "FROM alpine\nCOPY . /app\n", &[]).unwrap();
	let entries = tar_entries(&gz);
	assert!(
		!entries.iter().any(|(name, _, _)| name == ".env"),
		"the file the link names must still be excluded: {entries:?}"
	);
	let ignore = entries
		.iter()
		.rev()
		.find(|(name, _, _)| name == ".dockerignore")
		.expect("the ignore file the build reads is in the tar");
	assert_eq!(
		ignore.1,
		tar::EntryType::Regular,
		"the ignore file must be a regular file, not a link the engine may not follow"
	);
	assert!(String::from_utf8_lossy(&ignore.2)
		.lines()
		.any(|line| line == ".env"));
}

/// The engine prefers `.containerignore`, so a link under that name is the
/// file whose rules apply. The exclusion for the build secret must be written
/// under that name as a regular file.
#[cfg(unix)]
#[test]
fn a_containerignore_link_is_the_file_the_engine_reads_and_gets_the_secret_exclusion() {
	let dir = tempdir().unwrap();
	fs::write(dir.path().join("Dockerfile"), b"FROM alpine\nCOPY . /app\n").unwrap();
	fs::write(dir.path().join("ignore.shared"), b"*.log\n").unwrap();
	fs::write(dir.path().join(".dockerignore"), b"*.tmp\n").unwrap();
	std::os::unix::fs::symlink("ignore.shared", dir.path().join(".containerignore")).unwrap();

	let extra = vec![(".podup-build-secret-tok".to_string(), b"hunter2".to_vec())];
	let bytes = build_context_tar(dir.path(), "Dockerfile", &extra).unwrap();
	let entries = tar_entries(&bytes);
	let engine_file = entries
		.iter()
		.rev()
		.find(|(name, _, _)| name == ".containerignore")
		.expect("the ignore file the engine reads is in the tar");
	assert_eq!(
		engine_file.1,
		tar::EntryType::Regular,
		"the engine's ignore file must be a regular file"
	);
	assert!(String::from_utf8_lossy(&engine_file.2)
		.lines()
		.any(|line| line == ".podup-build-secret-tok"));
}

/// Without build secrets, a link to an ignore file is still read, and the
/// folder its rules exclude stays out of the context. The file the engine reads
/// is then a regular file: the link would name a target the tar does not hold.
#[cfg(unix)]
#[test]
fn a_dockerignore_link_whose_target_excludes_its_own_folder_is_packed_as_a_regular_file() {
	let dir = tempdir().unwrap();
	fs::write(dir.path().join("Dockerfile"), b"FROM alpine\nCOPY . /app\n").unwrap();
	fs::create_dir(dir.path().join(".rules")).unwrap();
	fs::write(dir.path().join(".rules/build.ignore"), b".rules\n").unwrap();
	fs::write(dir.path().join(".rules/secret.txt"), b"PRIVATE-MARKER").unwrap();
	std::os::unix::fs::symlink(".rules/build.ignore", dir.path().join(".dockerignore")).unwrap();

	let bytes = build_context_tar(dir.path(), "Dockerfile", &[]).unwrap();
	let entries = tar_entries(&bytes);
	assert!(
		!entries
			.iter()
			.any(|(name, _, _)| name.starts_with(".rules")),
		"the folder the link's rules exclude must stay out: {entries:?}"
	);
	let ignore = entries
		.iter()
		.rev()
		.find(|(name, _, _)| name == ".dockerignore")
		.expect("the ignore file the build reads is in the tar");
	assert_eq!(
		ignore.1,
		tar::EntryType::Regular,
		"the ignore file must be a regular file, not a link to a target outside the tar"
	);
	assert!(String::from_utf8_lossy(&ignore.2)
		.lines()
		.any(|line| line == ".rules"));
}
