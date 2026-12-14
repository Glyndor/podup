//! What `config` does when the standard error it would write a warning to refuses
//! the write: a full device, and a pipe whose reader is gone. Both ends are the
//! ones the command has always had; these rows keep them from changing unnoticed.
//!
//! The helpers (`bin`, `compose_file`) come from
//! `tests/cli/surface/cli_diagnostics.rs` via `use super::*`.

use super::*;

use std::os::unix::process::ExitStatusExt;
use std::process::{Output, Stdio};

/// One service with an unsupported key, so `config` has one warning to print.
const COMPOSE: &str = "services:\n  web:\n    image: alpine\n    bogus_field: oops\n";

/// Run `podup config` on `COMPOSE` with the given standard error and with
/// `RUST_LOG` set to `rust_log`, or removed when it is `None`.
fn config_with_stderr(stderr: Stdio, rust_log: Option<&str>) -> Output {
	let (_dir, file) = compose_file("compose.yaml", COMPOSE);
	let mut command = Command::new(bin());
	command
		.arg("-f")
		.arg(&file)
		.arg("config")
		.env_remove("NO_COLOR")
		.stderr(stderr);
	match rust_log {
		Some(value) => {
			command.env("RUST_LOG", value);
		}
		None => {
			command.env_remove("RUST_LOG");
		}
	}
	command.output().expect("run podup config")
}

/// A device that refuses every write with "no space left".
fn full_device() -> Stdio {
	Stdio::from(
		fs::OpenOptions::new()
			.write(true)
			.open("/dev/full")
			.expect("open /dev/full"),
	)
}

/// The write end of a pipe nobody reads.
fn closed_pipe() -> Stdio {
	let (reader, writer) = std::io::pipe().expect("create a pipe");
	drop(reader);
	Stdio::from(writer)
}

/// With a full device as standard error, the warning cannot be written and the
/// run ends by the abort signal before it prints any YAML.
#[test]
fn a_full_device_stops_the_run_at_the_warning() {
	let output = config_with_stderr(full_device(), None);
	assert_eq!(
		output.status.signal(),
		Some(6),
		"the run ends by the abort signal; status: {:?}",
		output.status
	);
	assert!(output.stdout.is_empty(), "no YAML is printed");
}

/// With a full device as standard error but nothing to print, the run succeeds
/// and the YAML is written, because no warning needs the device.
#[test]
fn a_full_device_is_harmless_with_nothing_to_print() {
	let output = config_with_stderr(full_device(), Some("off"));
	assert!(
		output.status.success(),
		"config succeeds; status: {:?}",
		output.status
	);
	assert!(
		String::from_utf8_lossy(&output.stdout).contains("services:"),
		"stdout carries the YAML"
	);
}

/// With a closed pipe as standard error, the warning is dropped and the run
/// ends quietly with success before it prints any YAML.
#[test]
fn a_closed_pipe_ends_the_run_quietly_at_the_warning() {
	let output = config_with_stderr(closed_pipe(), None);
	assert_eq!(
		output.status.code(),
		Some(0),
		"the run ends with success; status: {:?}",
		output.status
	);
	assert!(output.stdout.is_empty(), "the run ends before the YAML");
}

/// With a closed pipe as standard error but nothing to print, the run succeeds
/// and the YAML is written.
#[test]
fn a_closed_pipe_is_harmless_with_nothing_to_print() {
	let output = config_with_stderr(closed_pipe(), Some("off"));
	assert!(
		output.status.success(),
		"config succeeds; status: {:?}",
		output.status
	);
	assert!(
		String::from_utf8_lossy(&output.stdout).contains("services:"),
		"stdout carries the YAML"
	);
}
