use super::*;

use std::io::Write;
use std::path::Path;

/// Helper for the file-hash tests: write `contents` to `name` in `dir` and
/// return the path. The secret/config source in the compose fixture points at
/// the same name so the resolver reads what we just wrote.
fn write_secret_file(dir: &Path, name: &str, contents: &[u8]) -> std::path::PathBuf {
	let path = dir.join(name);
	let mut f = std::fs::File::create(&path).expect("create secret fixture");
	f.write_all(contents).expect("write secret fixture");
	f.sync_all().ok();
	path
}

#[test]
fn config_hash_tracks_file_secret_bytes() {
	// Rotating a `file:` secret must change the hash so the container is
	// recreated to pick up the new (point-in-time) native secret. The
	// fixture is the same shape as the issue's reproducer.
	let base = temp_base();
	let file_path = write_secret_file(base.path(), "s.txt", b"v1");
	let yaml = format!(
		"services:\n  web:\n    image: x\n    secrets: [s]\nsecrets:\n  s:\n    file: {}\n",
		file_path.display()
	);
	let file = parse_str(&yaml).unwrap();
	let h1 = config_hash(
		&file.services["web"],
		&file,
		PROJECT,
		base.path(),
		&empty_digests(),
		&empty_env(),
	)
	.unwrap();
	std::fs::write(&file_path, b"v2").unwrap();
	let h2 = config_hash(
		&file.services["web"],
		&file,
		PROJECT,
		base.path(),
		&empty_digests(),
		&empty_env(),
	)
	.unwrap();
	assert_ne!(
		h1, h2,
		"changing only the file behind a file: secret must change the hash"
	);
}

#[test]
fn config_hash_stable_when_file_bytes_unchanged() {
	// Rewriting the same bytes (e.g. touch / chmod / atomic rename) must not
	// flap the hash and trigger a spurious recreate.
	let base = temp_base();
	let file_path = write_secret_file(base.path(), "s.txt", b"v1");
	let yaml = format!(
		"services:\n  web:\n    image: x\n    secrets: [s]\nsecrets:\n  s:\n    file: {}\n",
		file_path.display()
	);
	let file = parse_str(&yaml).unwrap();
	let h1 = config_hash(
		&file.services["web"],
		&file,
		PROJECT,
		base.path(),
		&empty_digests(),
		&empty_env(),
	)
	.unwrap();
	std::fs::write(&file_path, b"v1").unwrap();
	let h2 = config_hash(
		&file.services["web"],
		&file,
		PROJECT,
		base.path(),
		&empty_digests(),
		&empty_env(),
	)
	.unwrap();
	assert_eq!(
		h1, h2,
		"rewriting the same file bytes must leave the hash unchanged"
	);
}

#[test]
fn config_hash_tracks_file_config_bytes() {
	// The same recreate-on-rotation contract as file secrets applies to
	// file configs.
	let base = temp_base();
	let file_path = write_secret_file(base.path(), "c.txt", b"a");
	let yaml = format!(
		"services:\n  web:\n    image: x\n    configs: [c]\nconfigs:\n  c:\n    file: {}\n",
		file_path.display()
	);
	let file = parse_str(&yaml).unwrap();
	let h1 = config_hash(
		&file.services["web"],
		&file,
		PROJECT,
		base.path(),
		&empty_digests(),
		&empty_env(),
	)
	.unwrap();
	std::fs::write(&file_path, b"b").unwrap();
	let h2 = config_hash(
		&file.services["web"],
		&file,
		PROJECT,
		base.path(),
		&empty_digests(),
		&empty_env(),
	)
	.unwrap();
	assert_ne!(
		h1, h2,
		"changing only the file behind a file: config must change the hash"
	);
}

#[test]
fn config_hash_missing_file_errors_with_path() {
	// A missing or unreadable file must surface as an error carrying the path.
	// An empty contribution would make a vanished file look unchanged, the same
	// failure the issue measured whenever the host edit was preceded by a delete.
	let base = temp_base();
	let missing = base.path().join("does-not-exist.txt");
	let yaml = format!(
		"services:\n  web:\n    image: x\n    secrets: [s]\nsecrets:\n  s:\n    file: {}\n",
		missing.display()
	);
	let file = parse_str(&yaml).unwrap();
	let err = config_hash(
		&file.services["web"],
		&file,
		PROJECT,
		base.path(),
		&empty_digests(),
		&empty_env(),
	)
	.unwrap_err();
	let msg = err.to_string();
	assert!(
		msg.contains(&*missing.to_string_lossy()),
		"error must name the missing file path {missing:?}: {msg}",
	);
}

#[test]
fn config_hash_distinguishes_file_secret_from_inline_with_same_bytes() {
	// Same `name`, same bytes, different source: an inline `content:` and a
	// `file:` that resolve to the same string must still hash differently,
	// because the two sources reach the container through different secrets
	// management and a future `up` must not silently flatten one into the
	// other.
	let base = temp_base();
	let file_path = write_secret_file(base.path(), "s.txt", b"shared");
	let file_yaml = format!(
		"services:\n  web:\n    image: x\n    secrets: [s]\nsecrets:\n  s:\n    file: {}\n",
		file_path.display()
	);
	let inline_yaml =
		"services:\n  web:\n    image: x\n    secrets: [s]\nsecrets:\n  s:\n    content: shared\n";
	let file = parse_str(&file_yaml).unwrap();
	let inline = parse_str(inline_yaml).unwrap();
	let h_file = config_hash(
		&file.services["web"],
		&file,
		PROJECT,
		base.path(),
		&empty_digests(),
		&empty_env(),
	)
	.unwrap();
	let h_inline = config_hash(
		&inline.services["web"],
		&inline,
		PROJECT,
		base.path(),
		&empty_digests(),
		&empty_env(),
	)
	.unwrap();
	assert_ne!(
		h_file, h_inline,
		"a file: secret and an inline secret with the same bytes must hash differently"
	);
}

/// The config hash of a service whose `file:` secret is `path`, computed on a
/// thread so that a read which waited on a pipe fails the test instead of
/// hanging it.
#[cfg(unix)]
fn hash_of_file_secret_within_budget(path: std::path::PathBuf) -> Result<String, String> {
	let (tx, rx) = std::sync::mpsc::channel();
	std::thread::spawn(move || {
		let base = path.parent().unwrap_or(Path::new(".")).to_path_buf();
		let yaml = format!(
			"services:\n  web:\n    image: x\n    secrets: [s]\nsecrets:\n  s:\n    file: {}\n",
			path.display()
		);
		let hash = parse_str(&yaml)
			.map_err(|e| e.to_string())
			.and_then(|file| {
				config_hash(
					&file.services["web"],
					&file,
					PROJECT,
					&base,
					&empty_digests(),
					&empty_env(),
				)
				.map_err(|e| e.to_string())
			});
		let _ = tx.send(hash);
	});
	rx.recv_timeout(std::time::Duration::from_secs(10))
		.expect("the read must not wait on a pipe")
}

/// A `file:` secret that is a link is hashed by the file it names, as the
/// file is what gets mounted.
#[cfg(unix)]
#[test]
fn a_file_secret_that_is_a_link_is_hashed_by_the_file_it_names() {
	let base = temp_base();
	let real = write_secret_file(base.path(), "real.txt", b"v1");
	let link = base.path().join("link.txt");
	std::os::unix::fs::symlink(&real, &link).unwrap();
	let through_link = hash_of_file_secret_within_budget(link).expect("a link is read");
	let direct = hash_of_file_secret_within_budget(real).expect("the file is read");
	assert_eq!(through_link, direct);
}

/// A link to a pipe or to a directory is refused on the descriptor that was
/// opened, and a pipe is not waited for.
#[cfg(unix)]
#[test]
fn a_file_secret_that_is_a_link_to_a_pipe_or_a_directory_is_refused_without_waiting() {
	let base = temp_base();
	let pipe = base.path().join("pipe");
	assert!(std::process::Command::new("mkfifo")
		.arg(&pipe)
		.status()
		.expect("mkfifo")
		.success());
	let sub = base.path().join("sub");
	std::fs::create_dir(&sub).unwrap();
	let to_pipe = base.path().join("to-pipe");
	std::os::unix::fs::symlink(&pipe, &to_pipe).unwrap();
	let to_dir = base.path().join("to-dir");
	std::os::unix::fs::symlink(&sub, &to_dir).unwrap();
	let err = hash_of_file_secret_within_budget(to_pipe).expect_err("a pipe is not a secret file");
	assert!(err.contains("not a regular file"), "{err}");
	let err = hash_of_file_secret_within_budget(to_dir).expect_err("a directory is not a secret");
	assert!(err.contains("not a regular file"), "{err}");
}

/// A link that leads nowhere says the file does not exist, with the path the
/// project wrote.
#[cfg(unix)]
#[test]
fn a_file_secret_that_is_a_dangling_link_says_the_file_does_not_exist() {
	let base = temp_base();
	let link = base.path().join("gone.txt");
	std::os::unix::fs::symlink(base.path().join("missing.txt"), &link).unwrap();
	let err = hash_of_file_secret_within_budget(link).expect_err("a dangling link is an error");
	assert!(err.contains("does not exist"), "{err}");
	assert!(err.contains("gone.txt"), "{err}");
}

/// A `file:` secret that is missing, and not a link, is reported as not existing,
/// with the path it was looked for at.
#[cfg(unix)]
#[test]
fn a_file_secret_that_does_not_exist_says_so_and_names_the_path() {
	let base = temp_base();
	let missing = base.path().join("s.txt");
	let err =
		hash_of_file_secret_within_budget(missing.clone()).expect_err("a missing file is an error");
	assert!(err.contains("the file does not exist"), "{err}");
	assert!(err.contains(&*missing.to_string_lossy()), "{err}");
}

/// A `file:` secret that is a link to itself through another link is an error
/// that names the link as it was written, and it is returned without waiting.
#[cfg(unix)]
#[test]
fn a_file_secret_that_is_a_symlink_loop_is_an_error_naming_the_link() {
	let base = temp_base();
	let a = base.path().join("a.txt");
	let b = base.path().join("b.txt");
	std::os::unix::fs::symlink(&b, &a).unwrap();
	std::os::unix::fs::symlink(&a, &b).unwrap();
	let err = hash_of_file_secret_within_budget(a).expect_err("a loop of links is an error");
	assert!(err.contains("a.txt"), "{err}");
}
