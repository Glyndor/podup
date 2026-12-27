//! Running podman as a command: the output is read to the end, a command is
//! stopped at its limit, and a descendant does not hold the call.
use std::time::Duration;

use super::super::{run_capped, Answer};

/// A command that prints its output and exits 0 gives that output.
#[cfg(unix)]
#[test]
fn a_command_is_read_to_the_end() {
	let out = run_capped("echo", &["hello"], Duration::from_secs(5));
	assert_eq!(out, Answer::Output("hello\n".to_string()));
}

/// A command that is still running at the limit is stopped, and gives no answer.
#[cfg(unix)]
#[test]
fn a_command_that_hangs_is_stopped_at_the_limit() {
	let started = std::time::Instant::now();
	let out = run_capped("sleep", &["30"], Duration::from_millis(200));
	assert_eq!(out, Answer::Failed);
	assert!(started.elapsed() < Duration::from_secs(10));
}

/// A command that exits at once but leaves a descendant holding its output open
/// gives nothing, and the call returns at its limit: the descendant does not hold
/// the call. The descendant ends by itself after its sleep.
#[cfg(unix)]
#[test]
fn a_descendant_holding_the_output_does_not_hold_an_exited_command() {
	let started = std::time::Instant::now();
	let out = run_capped("sh", &["-c", "sleep 5 & exit 0"], Duration::from_secs(1));
	assert_eq!(out, Answer::Failed);
	assert!(
		started.elapsed() < Duration::from_secs(4),
		"{:?}",
		started.elapsed()
	);
}

/// A command still running at its limit, with a descendant holding its output
/// open, is killed at the limit and the call returns there. The descendant ends
/// by itself after its sleep.
#[cfg(unix)]
#[test]
fn a_descendant_holding_the_output_does_not_hold_a_command_past_the_limit() {
	let started = std::time::Instant::now();
	let out = run_capped(
		"sh",
		&["-c", "sleep 5 & sleep 2"],
		Duration::from_millis(300),
	);
	assert_eq!(out, Answer::Failed);
	assert!(
		started.elapsed() < Duration::from_secs(3),
		"{:?}",
		started.elapsed()
	);
}

/// A program that cannot be started is not installed: the lookup may use the
/// default pipe, but only after a verified absence.
#[test]
fn a_missing_program_is_not_installed() {
	let out = run_capped(
		"podup-no-such-program-for-tests",
		&[],
		Duration::from_secs(1),
	);
	assert_eq!(out, Answer::NotInstalled);
}

/// A descendant that writes without end does not get an answer: the reader
/// stops at the output limit, so the buffer is bounded, and the command is
/// killed at the deadline.
#[cfg(unix)]
#[test]
fn an_endless_output_gives_no_answer_within_the_deadline() {
	let started = std::time::Instant::now();
	let out = run_capped("sh", &["-c", "yes"], Duration::from_secs(1));
	assert_eq!(out, Answer::Failed);
	assert!(
		started.elapsed() < Duration::from_secs(4),
		"{:?}",
		started.elapsed()
	);
}

/// A command that prints and exits with status 1 gives no answer.
#[cfg(unix)]
#[test]
fn a_command_that_exits_with_an_error_status_is_failed() {
	let out = run_capped("sh", &["-c", "echo out; exit 1"], Duration::from_secs(5));
	assert_eq!(out, Answer::Failed);
}

/// A file that exists but is not executable is not a missing program: it is a
/// failure, not `NotInstalled`.
#[cfg(unix)]
#[test]
fn a_file_that_is_not_executable_is_failed_not_not_installed() {
	use std::os::unix::fs::PermissionsExt;
	let dir = tempfile::tempdir().expect("create the test directory");
	let file = dir.path().join("podman-not-executable");
	std::fs::write(&file, b"#!/bin/sh\necho out\n").expect("write the test file");
	std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644))
		.expect("clear the execute bit");
	let out = run_capped(
		file.to_str().expect("utf-8 test path"),
		&[],
		Duration::from_secs(5),
	);
	assert_eq!(out, Answer::Failed);
}

/// A successful command whose output is exactly the limit is accepted.
#[cfg(unix)]
#[test]
fn an_output_of_exactly_the_limit_is_accepted() {
	let limit = super::super::OUTPUT_LIMIT;
	let out = run_capped(
		"head",
		&["-c", &limit.to_string(), "/dev/zero"],
		Duration::from_secs(10),
	);
	assert_eq!(out, Answer::Output("\0".repeat(limit as usize)));
}

/// A successful command whose output is one byte over the limit is failed.
#[cfg(unix)]
#[test]
fn an_output_one_byte_over_the_limit_is_failed() {
	let limit = super::super::OUTPUT_LIMIT;
	let out = run_capped(
		"head",
		&["-c", &(limit + 1).to_string(), "/dev/zero"],
		Duration::from_secs(10),
	);
	assert_eq!(out, Answer::Failed);
}

/// A successful command whose output is not UTF-8 is failed.
#[cfg(unix)]
#[test]
fn a_successful_output_that_is_not_utf8_is_failed() {
	let out = run_capped("sh", &["-c", "printf '\\377\\376'"], Duration::from_secs(5));
	assert_eq!(out, Answer::Failed);
}
