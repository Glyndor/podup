use super::*;

/// A pattern without a slash names a file at the root of the context, as in
/// Docker: `*.txt` leaves `app/requirements.txt` in the context.
#[test]
fn a_pattern_without_a_slash_matches_only_at_the_root_of_the_context() {
	let dir = tempdir().unwrap();
	fs::write(dir.path().join("Dockerfile"), b"FROM alpine\n").unwrap();
	fs::write(dir.path().join("notes.txt"), b"notes").unwrap();
	fs::create_dir(dir.path().join("app")).unwrap();
	fs::write(dir.path().join("app/requirements.txt"), b"flask").unwrap();
	fs::write(dir.path().join(".dockerignore"), b"*.txt\n").unwrap();

	let bytes = build_context_tar(dir.path(), "Dockerfile", &[]).unwrap();
	let names: Vec<String> = tar_entries(&bytes).into_iter().map(|(n, _, _)| n).collect();
	assert!(
		names.iter().any(|n| n == "app/requirements.txt"),
		"`*.txt` must not reach into app/: {names:?}"
	);
	assert!(!names.iter().any(|n| n == "notes.txt"), "{names:?}");
}

/// The control: `**/` is the way to ask for a pattern at any depth.
#[test]
fn a_double_star_pattern_still_matches_at_any_depth() {
	let dir = tempdir().unwrap();
	fs::write(dir.path().join("Dockerfile"), b"FROM alpine\n").unwrap();
	fs::create_dir(dir.path().join("app")).unwrap();
	fs::write(dir.path().join("app/requirements.txt"), b"flask").unwrap();
	fs::write(dir.path().join(".dockerignore"), b"**/*.txt\n").unwrap();

	let bytes = build_context_tar(dir.path(), "Dockerfile", &[]).unwrap();
	let names: Vec<String> = tar_entries(&bytes).into_iter().map(|(n, _, _)| n).collect();
	assert!(
		!names.iter().any(|n| n == "app/requirements.txt"),
		"{names:?}"
	);
}

/// A file under an excluded folder stays excluded when the negation has no
/// slash and so names only the root: `secrets/` then `!*.json` keeps
/// `secrets/prod.json` out of the context.
#[test]
fn a_root_negation_does_not_re_include_a_file_under_an_excluded_folder() {
	let dir = tempdir().unwrap();
	fs::write(dir.path().join("Dockerfile"), b"FROM alpine\n").unwrap();
	fs::create_dir(dir.path().join("secrets")).unwrap();
	fs::write(dir.path().join("secrets/prod.json"), b"{}").unwrap();
	fs::write(dir.path().join(".dockerignore"), b"secrets/\n!*.json\n").unwrap();

	let bytes = build_context_tar(dir.path(), "Dockerfile", &[]).unwrap();
	let names: Vec<String> = tar_entries(&bytes).into_iter().map(|(n, _, _)| n).collect();
	assert!(!names.iter().any(|n| n == "secrets/prod.json"), "{names:?}");
}
