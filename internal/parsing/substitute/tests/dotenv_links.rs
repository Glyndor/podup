//! A `.env` that is a link is read through it: a link to a file is read, a link
//! to a pipe or a directory is refused without waiting, and a link that leads
//! nowhere is reported as a file that does not exist.

/// The strict `.env` layer of `dir`, read on a thread. A read that waited on a
/// pipe fails here instead of hanging the run.
#[cfg(unix)]
fn strict_layer_within_budget(
	dir: std::path::PathBuf,
) -> Result<std::collections::HashMap<String, String>, String> {
	let (tx, rx) = std::sync::mpsc::channel();
	std::thread::spawn(move || {
		let layer = crate::substitute::dotenv_layer(&dir, &[]).map_err(|e| e.to_string());
		let _ = tx.send(layer);
	});
	rx.recv_timeout(std::time::Duration::from_secs(10))
		.expect("the read must not wait on a pipe")
}

#[cfg(unix)]
#[test]
fn a_dangling_dotenv_link_says_the_file_does_not_exist() {
	let dir = tempfile::tempdir().unwrap();
	std::os::unix::fs::symlink("missing.env", dir.path().join(".env")).unwrap();
	let err = strict_layer_within_budget(dir.path().to_path_buf())
		.expect_err("a link that leads nowhere is an error when strict");
	assert!(err.contains("does not exist"), "{err}");
	assert!(err.contains(".env"), "{err}");
}

/// A `.env` link to a pipe or to a directory is refused, and a pipe is not
/// waited for.
#[cfg(unix)]
#[test]
fn a_dotenv_link_to_a_pipe_or_a_directory_is_refused_without_waiting() {
	let dir = tempfile::tempdir().unwrap();
	let pipe = dir.path().join("pipe");
	assert!(std::process::Command::new("mkfifo")
		.arg(&pipe)
		.status()
		.expect("mkfifo")
		.success());
	let sub = dir.path().join("sub");
	std::fs::create_dir(&sub).unwrap();
	let env_dir = dir.path().join("pipe-env");
	std::fs::create_dir(&env_dir).unwrap();
	std::os::unix::fs::symlink(&pipe, env_dir.join(".env")).unwrap();
	let dir_env = dir.path().join("dir-env");
	std::fs::create_dir(&dir_env).unwrap();
	std::os::unix::fs::symlink(&sub, dir_env.join(".env")).unwrap();
	let err = strict_layer_within_budget(env_dir).expect_err("a pipe is not a .env file");
	assert!(err.contains(".env"), "{err}");
	let err = strict_layer_within_budget(dir_env).expect_err("a directory is not a .env file");
	assert!(err.contains(".env"), "{err}");
}

/// A `.env` that is a link to a regular file gives the strict layer the values of
/// that file.
#[cfg(unix)]
#[test]
fn a_dotenv_link_to_a_file_gives_the_strict_layer_its_values() {
	let dir = tempfile::tempdir().unwrap();
	std::fs::write(dir.path().join("real.env"), "LINKED_STRICT_KEY=7\n").unwrap();
	std::os::unix::fs::symlink("real.env", dir.path().join(".env")).unwrap();
	let layer = strict_layer_within_budget(dir.path().to_path_buf())
		.expect("a link to a regular file is read");
	assert_eq!(
		layer.get("LINKED_STRICT_KEY").map(String::as_str),
		Some("7")
	);
}
