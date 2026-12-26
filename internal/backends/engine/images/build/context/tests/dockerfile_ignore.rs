use super::*;

/// A Dockerfile with its own ignore file (`app.Dockerfile.dockerignore`) is
/// built with that file alone: the root `.dockerignore` does not apply to it.
#[test]
fn a_dockerfile_specific_ignore_file_replaces_the_root_one() {
	let dir = tempdir().unwrap();
	fs::write(
		dir.path().join("app.Dockerfile"),
		b"FROM alpine\nCOPY src /src\n",
	)
	.unwrap();
	fs::create_dir(dir.path().join("src")).unwrap();
	fs::write(dir.path().join("src/main.rs"), b"fn main() {}").unwrap();
	fs::write(dir.path().join(".dockerignore"), b"*\n").unwrap();
	fs::write(dir.path().join("app.Dockerfile.dockerignore"), b".git\n").unwrap();

	let bytes = build_context_tar(dir.path(), "app.Dockerfile", &[]).unwrap();
	let names: Vec<String> = tar_entries(&bytes).into_iter().map(|(n, _, _)| n).collect();
	assert!(
		names.iter().any(|n| n == "src/main.rs"),
		"the root `*` must not drop src/ from a build with its own ignore file: {names:?}"
	);
}

/// Without a root ignore file, the Dockerfile's own file still excludes what
/// it names: the entries it lists stay out of the context.
#[test]
fn a_dockerfile_specific_ignore_file_applies_when_there_is_no_root_file() {
	let dir = tempdir().unwrap();
	fs::write(
		dir.path().join("app.Dockerfile"),
		b"FROM alpine\nCOPY . /app\n",
	)
	.unwrap();
	fs::create_dir(dir.path().join(".git")).unwrap();
	fs::write(dir.path().join(".git/config"), b"[core]").unwrap();
	fs::write(dir.path().join("app.txt"), b"x").unwrap();
	fs::write(dir.path().join("app.Dockerfile.dockerignore"), b".git\n").unwrap();

	let bytes = build_context_tar(dir.path(), "app.Dockerfile", &[]).unwrap();
	let names: Vec<String> = tar_entries(&bytes).into_iter().map(|(n, _, _)| n).collect();
	assert!(
		!names.iter().any(|n| n.starts_with(".git/")),
		"the rules of the Dockerfile's own ignore file must apply: {names:?}"
	);
	assert!(names.iter().any(|n| n == "app.txt"), "{names:?}");
}

/// Both Dockerfile-specific names exist: the one the engine prefers,
/// `<dockerfile>.containerignore`, is the one that applies.
#[test]
fn a_dockerfile_containerignore_wins_over_its_dockerignore() {
	let dir = tempdir().unwrap();
	fs::write(dir.path().join("app.Dockerfile"), b"FROM alpine\n").unwrap();
	fs::write(dir.path().join("a.txt"), b"A").unwrap();
	fs::write(dir.path().join("b.txt"), b"B").unwrap();
	fs::write(
		dir.path().join("app.Dockerfile.containerignore"),
		b"a.txt\n",
	)
	.unwrap();
	fs::write(dir.path().join("app.Dockerfile.dockerignore"), b"b.txt\n").unwrap();

	let bytes = build_context_tar(dir.path(), "app.Dockerfile", &[]).unwrap();
	let names: Vec<String> = tar_entries(&bytes).into_iter().map(|(n, _, _)| n).collect();
	assert!(!names.iter().any(|n| n == "a.txt"), "{names:?}");
	assert!(names.iter().any(|n| n == "b.txt"), "{names:?}");
}

/// The control: with only the root file present, the root file applies as it
/// always did.
#[test]
fn without_a_dockerfile_specific_file_the_root_ignore_file_applies() {
	let dir = tempdir().unwrap();
	fs::write(dir.path().join("app.Dockerfile"), b"FROM alpine\n").unwrap();
	fs::write(dir.path().join(".env"), b"PRIVATE-MARKER").unwrap();
	fs::write(dir.path().join(".dockerignore"), b".env\n").unwrap();

	let bytes = build_context_tar(dir.path(), "app.Dockerfile", &[]).unwrap();
	let names: Vec<String> = tar_entries(&bytes).into_iter().map(|(n, _, _)| n).collect();
	assert!(!names.iter().any(|n| n == ".env"), "{names:?}");
}
