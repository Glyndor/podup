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
