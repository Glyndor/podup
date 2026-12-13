//! Linking a unit asks the user manager over its bus.
//!
//! Twice on 2026-11-26 the manager dropped that connection in the middle of
//! the call ("Transport endpoint is not connected") on heads that do not touch
//! this code, and the cause was not found. The test is about the unit podup
//! writes, not about the manager keeping its bus up, so I retry that one error
//! and nothing else, and I record every retry so the next occurrence leaves
//! evidence.

use super::{bounded, command, diagnose, manager_unit_dir, said};
use std::os::unix::process::ExitStatusExt;
use std::path::Path;

/// Whether the text says the connection to the manager was lost. These are
/// the words the client and systemd use for it.
pub(super) fn is_bus_loss(stderr: &str) -> bool {
	stderr.contains("Transport endpoint is not connected")
		|| stderr.contains("Failed to connect to bus")
		|| stderr.contains("Failed to connect to user scope bus")
}

/// Whether the manager answers now: `systemctl --user` says its version and
/// exits with 0 while the bus is there.
fn manager_answers() -> bool {
	let mut cmd = command("systemctl");
	cmd.args(["--user", "show", "-p", "Version", "--value"]);
	bounded(cmd, 10).is_ok_and(|out| out.status.success() && !out.stdout.is_empty())
}

/// Whether `link` is a symlink that resolves to the same file as `expected`.
/// A link of the same name that points somewhere else is someone else's, and
/// taking it for mine would also hand it to the cleanup of the test.
fn link_points_to(link: &Path, expected: &Path) -> bool {
	if !std::fs::symlink_metadata(link).is_ok_and(|m| m.file_type().is_symlink()) {
		return false;
	}
	match (std::fs::canonicalize(link), std::fs::canonicalize(expected)) {
		(Ok(actual), Ok(expected)) => actual == expected,
		_ => false,
	}
}

/// Whether the unit is already linked, to the file asked for, in the user unit
/// directory. The manager may have made the link before it dropped the connection.
fn already_linked(unit: &str, expected: &Path) -> bool {
	manager_unit_dir().is_some_and(|dir| link_points_to(&dir.join(unit), expected))
}

/// How long I wait for the manager to answer again before the next attempt,
/// and how often I ask it while I wait.
fn wait_for_the_manager() {
	let limit = std::time::Instant::now() + std::time::Duration::from_secs(15);
	while std::time::Instant::now() < limit {
		if manager_answers() {
			return;
		}
		std::thread::sleep(std::time::Duration::from_millis(500));
	}
}

/// The retry a lost bus asks for, apart from how a link is run.
///
/// `attempt` runs one link and says what it printed, `linked` says whether the
/// link is there anyway, `wait` gives the manager time to answer again. A lost
/// bus is tried again, at most twice; every other failure ends at once.
fn retry_on_bus_loss(
	mut attempt: impl FnMut(u32) -> Result<std::process::Output, String>,
	linked: impl Fn() -> bool,
	mut wait: impl FnMut(),
) -> Result<(), String> {
	for attempt_number in 1..=3 {
		match attempt(attempt_number) {
			Ok(out) if out.status.success() => return Ok(()),
			Ok(out) if is_bus_loss(&String::from_utf8_lossy(&out.stderr)) => {
				if linked() {
					// The manager made the link before the connection dropped.
					return Ok(());
				}
				if attempt_number == 3 {
					return Err(format!(
						"the bus was lost on three attempts; the last said: {}",
						said(&out)
					));
				}
				wait();
			}
			Ok(out) => return Err(said(&out)),
			Err(e) => return Err(e),
		}
	}
	// The third attempt leaves the loop through a return above. The compiler
	// cannot see that, so the end of the function needs a value.
	Err("the link was not tried".to_string())
}

/// The link of the unit at `path`, with the retry a lost bus asks for.
///
/// The link runs once, with systemd's own debug log on stderr. When the
/// manager drops the bus in the middle of the call, that one error is tried
/// again, at most twice, and only after the manager answers again. Every
/// other failure ends the attempt at once.
pub(super) fn link_unit(path: &Path, unit: &str, phase: &str) -> Result<(), String> {
	retry_on_bus_loss(
		|n| {
			let mut cmd = command("systemctl");
			cmd.args(["--user", "link", path.to_str().unwrap()])
				.env("SYSTEMD_LOG_LEVEL", "debug")
				.env("SYSTEMD_LOG_TARGET", "console")
				.env("SYSTEMD_COLORS", "0");
			let result = bounded(cmd, 90);
			if let Ok(out) = &result {
				if is_bus_loss(&String::from_utf8_lossy(&out.stderr)) {
					// Taken before the retry, so the state of the manager is in
					// the log of the test.
					diagnose(&format!("link-lost-bus {phase} attempt {n}"));
				}
			}
			result
		},
		|| already_linked(unit, path),
		wait_for_the_manager,
	)
}

/// The words of a lost bus, and only those, are the ones that are retried.
#[test]
fn is_bus_loss_reads_the_words_of_a_lost_bus() {
	assert!(is_bus_loss(
		"Failed to link unit: Transport endpoint is not connected"
	));
	assert!(is_bus_loss("Failed to connect to bus: No medium found"));
	assert!(is_bus_loss(
		"Failed to connect to user scope bus via local transport: Connection refused"
	));
	assert!(!is_bus_loss(""));
	assert!(!is_bus_loss(
		"Failed to link unit: Unit file web.service does not exist."
	));
	assert!(!is_bus_loss("Failed to link unit: Access denied"));
}

/// An `Output` of a program that ended with `code` and said `stderr`.
fn printed(code: i32, stderr: &str) -> std::process::Output {
	std::process::Output {
		status: std::process::ExitStatus::from_raw(code << 8),
		stdout: Vec::new(),
		stderr: stderr.as_bytes().to_vec(),
	}
}

/// A link of the same name that points elsewhere is not the link asked for.
#[test]
fn link_points_to_only_a_link_to_the_same_file() {
	let dir = tempfile::tempdir().unwrap();
	let a = dir.path().join("a.service");
	let b = dir.path().join("b.service");
	let link = dir.path().join("l");
	std::fs::write(&a, "a").unwrap();
	std::fs::write(&b, "b").unwrap();
	std::os::unix::fs::symlink(&a, &link).unwrap();
	assert!(link_points_to(&link, &a));
	assert!(!link_points_to(&link, &b));
	// A plain file of the same name is not a link.
	assert!(!link_points_to(&a, &a));
	// A link whose target is gone points to nothing.
	std::fs::remove_file(&a).unwrap();
	assert!(!link_points_to(&link, &a));
}

/// A bus that is lost once is tried again, and the second attempt links.
#[test]
fn a_lost_bus_is_tried_again_until_the_link_works() {
	let attempts = std::cell::Cell::new(0u32);
	let waits = std::cell::Cell::new(0u32);
	let result = retry_on_bus_loss(
		|n| {
			attempts.set(attempts.get() + 1);
			if n == 1 {
				Ok(printed(
					1,
					"Failed to link unit: Transport endpoint is not connected",
				))
			} else {
				Ok(printed(0, ""))
			}
		},
		|| false,
		|| {
			waits.set(waits.get() + 1);
		},
	);
	assert!(result.is_ok(), "{result:?}");
	assert_eq!(attempts.get(), 2);
	assert_eq!(waits.get(), 1);
}

/// A link the manager made before the connection dropped ends the attempt.
#[test]
fn a_link_the_manager_already_made_ends_the_attempt() {
	let attempts = std::cell::Cell::new(0u32);
	let waits = std::cell::Cell::new(0u32);
	let result = retry_on_bus_loss(
		|_| {
			attempts.set(attempts.get() + 1);
			Ok(printed(
				1,
				"Failed to link unit: Transport endpoint is not connected",
			))
		},
		|| true,
		|| {
			waits.set(waits.get() + 1);
		},
	);
	assert!(result.is_ok(), "{result:?}");
	assert_eq!(attempts.get(), 1);
	assert_eq!(waits.get(), 0);
}

/// Three lost buses end the attempt, and say what the last one said.
#[test]
fn three_lost_buses_end_the_attempt() {
	let attempts = std::cell::Cell::new(0u32);
	let waits = std::cell::Cell::new(0u32);
	let result = retry_on_bus_loss(
		|_| {
			attempts.set(attempts.get() + 1);
			Ok(printed(
				1,
				"Failed to link unit: Transport endpoint is not connected",
			))
		},
		|| false,
		|| {
			waits.set(waits.get() + 1);
		},
	);
	let error = result.expect_err("three lost buses end the attempt");
	assert!(
		error.contains("the bus was lost on three attempts"),
		"{error}"
	);
	assert_eq!(attempts.get(), 3);
	assert_eq!(waits.get(), 2);
}

/// A failure that is not a lost bus ends the attempt at once.
#[test]
fn another_failure_ends_the_attempt_at_once() {
	let attempts = std::cell::Cell::new(0u32);
	let waits = std::cell::Cell::new(0u32);
	let result = retry_on_bus_loss(
		|_| {
			attempts.set(attempts.get() + 1);
			Ok(printed(1, "Failed to link unit: Access denied"))
		},
		|| panic!("the link is not asked for when the bus was not lost"),
		|| {
			waits.set(waits.get() + 1);
		},
	);
	let error = result.expect_err("another failure ends the attempt");
	assert!(error.contains("Access denied"), "{error}");
	assert_eq!(attempts.get(), 1);
	assert_eq!(waits.get(), 0);
}

/// A link that did not end in time ends the attempt at once.
#[test]
fn a_link_that_did_not_end_ends_the_attempt_at_once() {
	let attempts = std::cell::Cell::new(0u32);
	let waits = std::cell::Cell::new(0u32);
	let result = retry_on_bus_loss(
		|_| {
			attempts.set(attempts.get() + 1);
			Err("systemctl did not end in 90 s".to_string())
		},
		|| panic!("the link is not asked for when the bus was not lost"),
		|| {
			waits.set(waits.get() + 1);
		},
	);
	assert_eq!(result, Err("systemctl did not end in 90 s".to_string()));
	assert_eq!(attempts.get(), 1);
	assert_eq!(waits.get(), 0);
}

/// A link that worked says so on stderr, and that is not a failure to retry.
#[test]
fn a_link_that_worked_is_not_a_failure() {
	let attempts = std::cell::Cell::new(0u32);
	let result = retry_on_bus_loss(
		|_| {
			attempts.set(attempts.get() + 1);
			Ok(printed(0, "Transport endpoint is not connected"))
		},
		|| panic!("the link is not asked for when the link worked"),
		|| panic!("a link that worked is not waited for"),
	);
	assert!(result.is_ok(), "{result:?}");
	assert_eq!(attempts.get(), 1);
}
