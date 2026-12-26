use super::super::*;

/// Write an executable stub script and return its path.
#[cfg(unix)]
fn write_stub(dir: &Path, name: &str, body: &str) -> PathBuf {
	use std::os::unix::fs::PermissionsExt;
	let p = dir.join(name);
	std::fs::write(&p, body).unwrap();
	std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
	p
}

#[cfg(unix)]
#[test]
fn self_test_passes_for_a_zero_exit_and_fails_otherwise() {
	let dir = tempfile::tempdir().unwrap();
	// A binary that exits 0 and reports the expected version passes; a
	// non-zero exit fails.
	let ok = write_stub(
		dir.path(),
		"ok",
		"#!/bin/sh\necho \"podup 9.9.9\"\nexit 0\n",
	);
	let bad = write_stub(dir.path(), "bad", "#!/bin/sh\nexit 1\n");
	assert!(self_test(&ok, "9.9.9").is_ok());
	assert!(self_test(&bad, "9.9.9").is_err());
	// A non-executable / missing target is a spawn error, not a panic.
	assert!(self_test(&dir.path().join("nope"), "9.9.9").is_err());
}

/// The classification that silently did not work.
///
/// A real executable held open for writing cannot be run (the kernel
/// returns ETXTBSY) so this produces the genuine errno rather than a
/// hand-built error, and asserts the predicate the retry depends on. The
/// previous version of this check ran on an error already formatted into a
/// `String`, where the errno no longer exists: it returned false every time,
/// the retry never fired, and the flake it was written to prevent stayed.
///
/// Linux only, deliberately. Whether a given kernel refuses to exec a file
/// held open for writing, and for a script whether the check lands on the
/// script or on its interpreter, is that kernel's business, verified on
/// Linux. Asserting it elsewhere tests the platform rather than the
/// classifier, and writing the test so it passes vacuously where ETXTBSY
/// never fires would repeat the mistake this whole change is about. The
/// retry itself stays on every Unix: it is a no-op where the errno does not
/// occur.
#[cfg(target_os = "linux")]
#[test]
fn a_binary_open_for_writing_is_classified_as_text_file_busy() {
	let dir = tempfile::tempdir().unwrap();
	let target = dir.path().join("held");
	std::fs::copy("/bin/sh", &target).expect("/bin/sh is copyable");
	{
		use std::os::unix::fs::PermissionsExt;
		std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o755)).unwrap();
	}
	// Held across the spawn on purpose; dropping it closes the window.
	let _writer = std::fs::OpenOptions::new()
		.write(true)
		.open(&target)
		.unwrap();
	let err = std::process::Command::new(&target)
		.arg("-c")
		.arg("exit 0")
		.spawn()
		.expect_err("a binary open for writing must not be executable");
	assert!(
		is_text_file_busy(&err),
		"ETXTBSY must be recognised from the io::Error itself, got {err:?}"
	);
}

/// A release that printed a blank line before its version passes, as the
/// releases already published do.
#[cfg(unix)]
#[test]
fn self_test_accepts_a_version_after_blank_lines() {
	let dir = tempfile::tempdir().unwrap();
	let p = write_stub(
		dir.path(),
		"blank_first",
		"#!/bin/sh\nprintf '\\n\\npodup version v9.9.9\\n'\nexit 0\n",
	);
	assert!(self_test(&p, "9.9.9").is_ok());
}

/// A binary that prints nothing, or only blank lines, is reported as printing no
/// version, not as tampering.
#[cfg(unix)]
#[test]
fn self_test_reports_a_binary_that_prints_no_version() {
	let dir = tempfile::tempdir().unwrap();
	for (name, body) in [
		("silent", "#!/bin/sh\nexit 0\n"),
		("only_blank", "#!/bin/sh\nprintf '\\n\\n   \\n'\nexit 0\n"),
	] {
		let p = write_stub(dir.path(), name, body);
		let msg = format!("{}", self_test(&p, "9.9.9").unwrap_err());
		assert!(msg.contains("printed no version"), "{name}: {msg}");
		assert!(!msg.contains("tampering"), "{name}: {msg}");
	}
}

/// A first line with no end, longer than the reader's cap, is read only up to
/// the cap and reported as printing no version.
#[cfg(unix)]
#[test]
fn self_test_reports_an_unterminated_long_first_line_as_no_version() {
	let dir = tempfile::tempdir().unwrap();
	let p = write_stub(
		dir.path(),
		"long_line",
		"#!/bin/sh\nhead -c 5000 /dev/zero | tr '\\0' a\nexit 0\n",
	);
	let msg = format!("{}", self_test(&p, "9.9.9").unwrap_err());
	assert!(msg.contains("printed no version"), "{msg}");
	assert!(!msg.contains("tampering"), "{msg}");
}

#[cfg(unix)]
#[test]
fn self_test_rejects_a_version_mismatch() {
	let dir = tempfile::tempdir().unwrap();
	// A genuinely-signed but *older* replayed release exits 0 yet reports the
	// wrong version, so the rollback gate must reject it.
	let p = write_stub(
		dir.path(),
		"older",
		"#!/bin/sh\necho \"podup 1.0.0\"\nexit 0\n",
	);
	let err = self_test(&p, "9.9.9").unwrap_err();
	let msg = format!("{err}");
	assert!(msg.contains("rollback"), "{msg}");
	// A `v`-prefixed report still matches its unprefixed expectation.
	let v = write_stub(
		dir.path(),
		"vprefixed",
		"#!/bin/sh\necho \"podup v9.9.9\"\nexit 0\n",
	);
	assert!(self_test(&v, "9.9.9").is_ok());
}

/// The first text line skips the blank lines in front of it.
#[test]
fn first_text_line_skips_blank_lines() {
	use super::super::self_test::first_text_line;
	assert_eq!(
		first_text_line(&b"\n\n  podup version v9.9.9\n"[..]),
		"  podup version v9.9.9\n"
	);
	assert_eq!(
		first_text_line(&b"\r\npodup version v9.9.9\r\n"[..]),
		"podup version v9.9.9\r\n"
	);
}

/// Nothing, or only blank lines, leaves no text line.
#[test]
fn first_text_line_is_empty_without_text() {
	use super::super::self_test::first_text_line;
	assert_eq!(first_text_line(&b""[..]), "");
	assert_eq!(first_text_line(&b"\n \n\t\n"[..]), "");
}

/// A first line that never ends is read up to the 4096-byte cap and no further.
#[test]
fn first_text_line_stops_at_the_cap() {
	use super::super::self_test::first_text_line;
	let line = first_text_line(vec![b'a'; 5000].as_slice());
	assert_eq!(line.len(), 4096);
}

/// A binary with no version in its answer is reported as printing none, not as
/// tampering, and the message shows what it printed.
#[test]
fn a_binary_with_no_version_is_not_reported_as_tampering() {
	use super::super::self_test::check_reported_version;
	for read in ["", "  \n", "aaaa"] {
		let msg = check_reported_version(read, "9.9.9").unwrap_err();
		assert!(msg.contains("printed no version"), "{read:?}: {msg}");
		assert!(!msg.contains("tampering"), "{read:?}: {msg}");
	}
}

/// A version that was read and differs from the release is the tampering case.
#[test]
fn a_version_that_differs_is_reported_as_tampering() {
	use super::super::self_test::check_reported_version;
	let msg = check_reported_version("podup version v1.0.0\n", "9.9.9").unwrap_err();
	assert!(msg.contains("tampering"), "{msg}");
	assert!(msg.contains("v1.0.0"), "{msg}");
	assert!(check_reported_version("podup version v9.9.9\n", "9.9.9").is_ok());
}
