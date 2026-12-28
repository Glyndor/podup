//! A `.env` that cannot be used stops the command, and the message names the
//! file without printing any of its content.

use crate::substitute::dotenv_layer;

const SECRET: &str = "SECRET_TOKEN_DO_NOT_PRINT";

/// A folder named `.env` is not a file: the run stops and names it.
#[test]
fn a_folder_named_dotenv_stops_the_run_and_is_named() {
	let dir = tempfile::tempdir().unwrap();
	std::fs::create_dir(dir.path().join(".env")).unwrap();
	let err = dotenv_layer(dir.path(), &[]).expect_err("a folder is not an env file");
	let text = err.to_string();
	assert!(text.contains(".env"), "{text}");
	assert!(text.contains("cannot read env file"), "{text}");
}

/// A `.env` over the 16 MiB limit stops the run, names the file and prints
/// none of its content.
#[test]
fn an_oversize_dotenv_stops_the_run_without_printing_content() {
	let dir = tempfile::tempdir().unwrap();
	let limit = 16 * 1024 * 1024;
	let mut bytes = format!("{SECRET}=1\n").into_bytes();
	bytes.resize(limit + 1, b'#');
	std::fs::write(dir.path().join(".env"), &bytes).unwrap();
	let err = dotenv_layer(dir.path(), &[]).expect_err("an oversize env file is an error");
	let text = err.to_string();
	assert!(text.contains(".env"), "{text}");
	assert!(!text.contains(SECRET), "{text}");
}

/// A `.env` that the user cannot read stops the run, names the file and prints
/// none of its content. Skipped when the tests run as root, which reads any file.
#[cfg(unix)]
#[test]
fn an_unreadable_dotenv_stops_the_run_without_printing_content() {
	use std::os::unix::fs::PermissionsExt;
	let dir = tempfile::tempdir().unwrap();
	let path = dir.path().join(".env");
	std::fs::write(&path, format!("{SECRET}=1\n")).unwrap();
	std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
	if std::fs::read(&path).is_ok() {
		// Root reads a mode 000 file: there is nothing to refuse.
		eprintln!("skipped: the tests run as root");
		return;
	}
	let err = dotenv_layer(dir.path(), &[]).expect_err("an unreadable env file is an error");
	let text = err.to_string();
	assert!(text.contains(".env"), "{text}");
	assert!(!text.contains(SECRET), "{text}");
}
