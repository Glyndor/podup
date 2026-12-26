use super::*;

#[test]
fn additional_context_prefix_mapping() {
	let base = Path::new("/proj");
	assert_eq!(
		map_additional_context(base, "docker-image://alpine"),
		"image:alpine"
	);
	assert_eq!(
		map_additional_context(base, "https://example.org/ctx.tar"),
		"url:https://example.org/ctx.tar"
	);
	assert_eq!(
		map_additional_context(base, "git://example.org/r.git"),
		"url:git://example.org/r.git"
	);
	// Local paths are resolved against base_dir using the host's native path
	// separator, so compare against a `join`ed path rather than a literal.
	let local = map_additional_context(base, "sub/dir");
	assert!(local.starts_with("localpath:"));
	assert!(local.ends_with(&base.join("sub/dir").display().to_string()));
}

/// A local additional context applies its own ignore file, as BuildKit does
/// for named contexts: the secret and the VCS folder it lists stay out.
#[test]
fn a_local_additional_context_applies_its_own_ignore_file() {
	let dir = tempdir().unwrap();
	fs::write(dir.path().join(".env"), b"PRIVATE-MARKER").unwrap();
	fs::write(dir.path().join("keep.txt"), b"keep").unwrap();
	fs::create_dir(dir.path().join(".git")).unwrap();
	fs::write(dir.path().join(".git/config"), b"[core]").unwrap();
	fs::write(dir.path().join(".dockerignore"), b".env\n.git/\n").unwrap();

	let mut buf = Vec::new();
	stream_directory_tar(&mut buf, dir.path()).unwrap();
	let names: Vec<String> = tar_entries(&buf).into_iter().map(|(n, _, _)| n).collect();
	assert!(
		!names.iter().any(|n| n == ".env"),
		"the additional context's `.env` must stay out: {names:?}"
	);
	assert!(
		!names.iter().any(|n| n.starts_with(".git/")),
		"the additional context's `.git/` must stay out: {names:?}"
	);
	assert!(names.iter().any(|n| n == "keep.txt"), "{names:?}");
}

/// The control: an additional context with no ignore file is packed whole.
#[test]
fn a_local_additional_context_without_an_ignore_file_is_packed_whole() {
	let dir = tempdir().unwrap();
	fs::write(dir.path().join(".env"), b"PRIVATE-MARKER").unwrap();

	let mut buf = Vec::new();
	stream_directory_tar(&mut buf, dir.path()).unwrap();
	let names: Vec<String> = tar_entries(&buf).into_iter().map(|(n, _, _)| n).collect();
	assert!(names.iter().any(|n| n == ".env"), "{names:?}");
}
