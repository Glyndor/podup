use std::path::Path;

use crate::ComposeError;

/// How long to keep retrying a spawn that reports ETXTBSY.
///
/// The window is short by nature (it lasts only as long as some other process
/// holds a write descriptor to the file across its own exec) so a second is
/// generous. Bounded on purpose: a binary that is genuinely unrunnable must
/// reach the rollback, not wedge the updater retrying forever.
#[cfg(unix)]
const TEXT_FILE_BUSY_BUDGET: std::time::Duration = std::time::Duration::from_secs(1);

/// Spawn `target --version`, retrying while the kernel says the file is still
/// open for writing somewhere.
///
/// ETXTBSY is not a property of the binary: it means another process holds a
/// write descriptor to it across its own `exec`, and `O_CLOEXEC` does not close
/// that window. Treating it as a failed self-test rolls back a signed, verified,
/// perfectly good update over a race that resolves in milliseconds, and tells
/// the user their new version is broken.
pub(crate) fn spawn_version_probe(target: &Path) -> std::io::Result<std::process::Child> {
	use std::process::{Command, Stdio};

	let probe = || {
		Command::new(target)
			.arg("--version")
			.stdin(Stdio::null())
			.stdout(Stdio::piped())
			.stderr(Stdio::null())
			.spawn()
	};

	#[cfg(unix)]
	{
		let deadline = std::time::Instant::now() + TEXT_FILE_BUSY_BUDGET;
		loop {
			match probe() {
				Err(e) if super::is_text_file_busy(&e) && std::time::Instant::now() < deadline => {
					std::thread::sleep(std::time::Duration::from_millis(10));
				}
				other => return other,
			}
		}
	}
	#[cfg(not(unix))]
	{
		probe()
	}
}

/// Whether a spawn error is ETXTBSY, asked of the `io::Error` itself.
///
/// This has to happen before the error is formatted into a message: once it is
/// a `String` the errno is gone, and matching on the text would break under any
/// locale or libc that words it differently.
#[cfg(unix)]
pub(crate) fn is_text_file_busy(e: &std::io::Error) -> bool {
	// `ExecutableFileBusy` is the named form; the raw errno is compared too so
	// this holds on a toolchain where the mapping differs.
	e.kind() == std::io::ErrorKind::ExecutableFileBusy || e.raw_os_error() == Some(libc::ETXTBSY)
}

/// Confirm a freshly-installed binary runs and reports `expected_version` by
/// invoking `--version`, bounded by a timeout so a hung binary can't wedge the
/// updater. The version check closes the rollback window: a replayed older
/// (signed) release fails here and is rolled back.
pub(crate) fn self_test(target: &Path, expected_version: &str) -> crate::Result<()> {
	let out = probe_version(target, "the updated binary")?;
	check_reported_version(&out, expected_version).map_err(ComposeError::Update)
}

/// Judge the first line a binary printed on `--version` against the release
/// that was installed.
///
/// A line with no version in it, or no line at all, means the binary did not
/// answer; the message says what was read and does not suggest tampering. The
/// tampering text is for a version that was read and differs.
pub(crate) fn check_reported_version(read: &str, expected_version: &str) -> Result<(), String> {
	let reported_matches = read
		.split_whitespace()
		.any(|t| t == expected_version || t.trim_start_matches('v') == expected_version);
	if reported_matches {
		return Ok(());
	}
	let shown = read.trim();
	let reads_a_version = read
		.split_whitespace()
		.any(|t| super::super::verify::parse_version(t).is_ok());
	if !reads_a_version {
		return Err(format!(
			"updated binary printed no version on --version (read {shown:?})"
		));
	}
	Err(format!(
		"updated binary reports {shown:?} instead of the resolved release version \
		 {expected_version}; possible release-metadata tampering (rollback)"
	))
}

/// The version the binary at `target` reports, or `None` when it cannot be
/// asked or answers with nothing that reads as a version.
///
/// Asked under the install lock to learn what is installed now, as opposed to
/// what this process was started as: another update may have replaced the file
/// in between. A binary that cannot answer is not a reason to refuse an update,
/// which is also how such a binary gets repaired.
pub(crate) fn installed_version(target: &Path) -> Option<super::super::verify::Version> {
	let out = probe_version(target, "the installed binary").ok()?;
	out.split_whitespace()
		.find_map(|token| super::super::verify::parse_version(token).ok())
}

/// Run `target --version` within a deadline and return the first line it
/// printed. `what` names the binary in the errors.
fn probe_version(target: &Path, what: &str) -> crate::Result<String> {
	use std::time::{Duration, Instant};

	let mut child = super::spawn_version_probe(target)
		.map_err(|e| ComposeError::Update(format!("could not run {what}: {e}")))?;

	let deadline = Instant::now() + Duration::from_secs(10);
	let answer = read_first_line(child.stdout.take());
	let status = loop {
		match child.try_wait() {
			Ok(Some(status)) => break status,
			Ok(None) => {
				if Instant::now() >= deadline {
					let _ = child.kill();
					let _ = child.wait();
					return Err(ComposeError::Update(format!(
						"{what} did not respond to --version within 10s"
					)));
				}
				std::thread::sleep(Duration::from_millis(50));
			}
			Err(e) => {
				return Err(ComposeError::Update(format!(
					"waiting on {what} failed: {e}"
				)))
			}
		}
	};
	if !status.success() {
		return Err(ComposeError::Update(format!(
			"{what} exited with {status} on --version"
		)));
	}
	// The line is read by a thread of its own, so a descendant that outlived
	// the binary and still holds the pipe open cannot keep the updater waiting
	// past the deadline: the answer is the first line, not the end of the pipe.
	answer
		.recv_timeout(deadline.saturating_duration_since(Instant::now()))
		.map_err(|_| ComposeError::Update(format!("{what} did not report its version within 10s")))
}

/// The most `--version` output the self-test will read.
const VERSION_OUTPUT_CAP: u64 = 4096;

/// Read the first line with text on it from the probe's stdout on a helper
/// thread and hand it back over a channel.
///
/// The thread ends when it has that line, at end of file, or at the cap. If the
/// binary writes nothing and a descendant keeps the pipe open the thread stays
/// blocked on the read, but only until that descendant exits; the caller has
/// long since given up by then and the process does not wait for it.
fn read_first_line(stdout: Option<std::process::ChildStdout>) -> std::sync::mpsc::Receiver<String> {
	let (tx, rx) = std::sync::mpsc::channel();
	std::thread::spawn(move || {
		let line = stdout.map(first_text_line).unwrap_or_default();
		let _ = tx.send(line);
	});
	rx
}

/// The first line of `reader` that is not blank, read at most
/// [`VERSION_OUTPUT_CAP`] bytes in all.
///
/// Blank lines are skipped, as the releases already published print one before
/// their version. A line still open at the cap is returned as it is. Empty when
/// the reader holds no text line at all.
pub(crate) fn first_text_line(reader: impl std::io::Read) -> String {
	use std::io::{BufRead, BufReader};

	let mut reader = BufReader::new(reader.take(VERSION_OUTPUT_CAP));
	loop {
		let mut bytes = Vec::new();
		let read = reader.read_until(b'\n', &mut bytes);
		let line = String::from_utf8_lossy(&bytes).into_owned();
		let more = matches!(read, Ok(n) if n > 0);
		if !more || !line.trim().is_empty() {
			return line;
		}
	}
}
