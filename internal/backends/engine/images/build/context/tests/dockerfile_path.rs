use super::*;

/// `./Dockerfile` names the same file as `Dockerfile`: a blanket ignore must
/// not drop it from the context because the spelling differs.
#[test]
fn a_dockerfile_written_with_a_dot_segment_is_force_included() {
	let dir = tempdir().unwrap();
	fs::write(dir.path().join("Dockerfile"), b"FROM alpine\n").unwrap();
	fs::create_dir(dir.path().join("src")).unwrap();
	fs::write(dir.path().join("src/main.rs"), b"fn main() {}").unwrap();
	fs::write(dir.path().join(".dockerignore"), b"*\n!src\n").unwrap();

	let bytes = build_context_tar(dir.path(), "./Dockerfile", &[]).unwrap();
	let names: Vec<String> = tar_entries(&bytes).into_iter().map(|(n, _, _)| n).collect();
	assert!(
		names.iter().any(|n| n == "Dockerfile"),
		"the Dockerfile must reach the builder whatever the spelling: {names:?}"
	);
	assert!(names.iter().any(|n| n == "src/main.rs"), "{names:?}");
}

/// The folder of a Dockerfile written as `./docker/Dockerfile` is not pruned
/// by a blanket ignore, as it is not for `docker/Dockerfile`.
#[test]
fn a_dockerfile_in_a_dot_folder_survives_a_blanket_ignore() {
	let dir = tempdir().unwrap();
	fs::create_dir(dir.path().join("docker")).unwrap();
	fs::write(dir.path().join("docker/Dockerfile"), b"FROM alpine\n").unwrap();
	fs::write(dir.path().join("docker/notes.txt"), b"notes").unwrap();
	fs::write(dir.path().join(".dockerignore"), b"*\n").unwrap();

	let bytes = build_context_tar(dir.path(), "./docker/Dockerfile", &[]).unwrap();
	let names: Vec<String> = tar_entries(&bytes).into_iter().map(|(n, _, _)| n).collect();
	assert!(
		names.iter().any(|n| n == "docker/Dockerfile"),
		"the Dockerfile must reach the builder whatever the spelling: {names:?}"
	);
	assert!(!names.iter().any(|n| n == "docker/notes.txt"), "{names:?}");
}

/// A Dockerfile in a subfolder named as `sub/Dockerfile.dev` reaches the
/// builder under a blanket ignore, and the rest of its folder does not.
#[test]
fn a_dockerfile_in_a_subfolder_survives_a_blanket_ignore() {
	let dir = tempdir().unwrap();
	fs::create_dir(dir.path().join("sub")).unwrap();
	fs::write(dir.path().join("sub/Dockerfile.dev"), b"FROM alpine\n").unwrap();
	fs::write(dir.path().join("sub/notes.txt"), b"notes").unwrap();
	fs::write(dir.path().join(".dockerignore"), b"*\n").unwrap();

	let bytes = build_context_tar(dir.path(), "sub/Dockerfile.dev", &[]).unwrap();
	let names: Vec<String> = tar_entries(&bytes).into_iter().map(|(n, _, _)| n).collect();
	assert!(
		names.iter().any(|n| n == "sub/Dockerfile.dev"),
		"the Dockerfile must reach the builder: {names:?}"
	);
	assert!(!names.iter().any(|n| n == "sub/notes.txt"), "{names:?}");
}

/// The same Dockerfile written with a backslash, as a Windows user writes it
/// (`sub\Dockerfile.dev`), is found and sent under the same name.
#[cfg(windows)]
#[test]
fn a_windows_dockerfile_written_with_a_backslash_reaches_the_builder() {
	let dir = tempdir().unwrap();
	fs::create_dir(dir.path().join("sub")).unwrap();
	fs::write(dir.path().join("sub/Dockerfile.dev"), b"FROM alpine\n").unwrap();
	fs::write(dir.path().join("sub/notes.txt"), b"notes").unwrap();
	fs::write(dir.path().join(".dockerignore"), b"*\n").unwrap();

	let bytes = build_context_tar(dir.path(), r"sub\Dockerfile.dev", &[]).unwrap();
	let names: Vec<String> = tar_entries(&bytes).into_iter().map(|(n, _, _)| n).collect();
	assert!(
		names.iter().any(|n| n == "sub/Dockerfile.dev"),
		"the Dockerfile must reach the builder: {names:?}"
	);
	assert!(!names.iter().any(|n| n == "sub/notes.txt"), "{names:?}");
}
