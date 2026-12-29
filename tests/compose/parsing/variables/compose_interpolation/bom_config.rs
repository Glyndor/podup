//! `config` prints the same bytes for a compose file with a byte order mark as
//! for the same file without it, when the file comes from `COMPOSE_FILE` or
//! from standard input.

use std::io::Write;
use std::process::Stdio;

use tempfile::tempdir;

const DOCUMENT: &str = "services:\n  app:\n    image: docker.io/library/alpine:3.22\n";

fn with_mark(text: &str) -> Vec<u8> {
	let mut bytes = vec![0xEF, 0xBB, 0xBF];
	bytes.extend_from_slice(text.as_bytes());
	bytes
}

fn base_command(dir: &std::path::Path) -> std::process::Command {
	let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_podup"));
	cmd.current_dir(dir)
		.env("NO_COLOR", "1")
		.env_remove("COMPOSE_FILE")
		.env_remove("COMPOSE_PROFILES");
	cmd
}

/// `podup -p bom config` with the given environment, stdin and extra arguments.
fn config_stdout(
	dir: &std::path::Path,
	env_compose_file: Option<&str>,
	stdin: Option<&[u8]>,
	extra: &[&str],
) -> Vec<u8> {
	let mut cmd = base_command(dir);
	if let Some(value) = env_compose_file {
		cmd.env("COMPOSE_FILE", value);
	}
	cmd.args(extra).args(["-p", "bom", "config"]);
	cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
	if stdin.is_some() {
		cmd.stdin(Stdio::piped());
	}
	let mut child = cmd.spawn().unwrap();
	if let Some(bytes) = stdin {
		child.stdin.take().unwrap().write_all(bytes).unwrap();
	}
	let out = child.wait_with_output().unwrap();
	assert!(
		out.status.success(),
		"{}",
		String::from_utf8_lossy(&out.stderr)
	);
	out.stdout
}

#[test]
fn compose_file_variable_gives_the_same_bytes_with_the_mark() {
	let plain = tempdir().unwrap();
	std::fs::write(plain.path().join("compose.yaml"), DOCUMENT).unwrap();
	let marked = tempdir().unwrap();
	std::fs::write(marked.path().join("compose.yaml"), with_mark(DOCUMENT)).unwrap();
	assert_eq!(
		config_stdout(marked.path(), Some("compose.yaml"), None, &[]),
		config_stdout(plain.path(), Some("compose.yaml"), None, &[]),
	);
}

#[test]
fn standard_input_gives_the_same_bytes_with_the_mark() {
	let dir = tempdir().unwrap();
	assert_eq!(
		config_stdout(dir.path(), None, Some(&with_mark(DOCUMENT)), &["-f", "-"]),
		config_stdout(dir.path(), None, Some(DOCUMENT.as_bytes()), &["-f", "-"]),
	);
}
