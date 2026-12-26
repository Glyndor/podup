use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use super::ConcurrentOutcome;
use crate::engine::fake_podman::{self, FakeReply};
use crate::engine::query::{LogsDisplay, LogsOptions};
use crate::engine::Engine;

/// A running container, with the restarts its policy has made so far. Its policy
/// is `always`, so a clean end while it runs is the case the follow must tell apart.
pub(super) fn running(restarts: i64) -> String {
	format!(
		r#"{{"RestartCount":{restarts},"State":{{"Status":"running"}},"HostConfig":{{"RestartPolicy":{{"Name":"always"}}}}}}"#
	)
}

/// A container that has just stopped: its status, its exit code, its restart
/// policy and the restarts its policy has made so far, as the inspect reports them.
pub(super) fn stopped(exit_code: i64, policy: &str, restarts: i64) -> String {
	format!(
		r#"{{"RestartCount":{restarts},"State":{{"Status":"exited","ExitCode":{exit_code}}},"HostConfig":{{"RestartPolicy":{{"Name":"{policy}"}}}}}}"#
	)
}

/// One multiplexed stdout frame carrying `line`, which ends in a newline.
pub(super) fn frame(line: &str) -> String {
	let length = char::from(u8::try_from(line.len()).unwrap());
	format!("\u{1}\0\0\0\0\0\0{length}{line}")
}

fn engine(fake: &fake_podman::FakePodman) -> Engine {
	Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir())
}

/// Follow `proj-web-1` with the prefix off, and return the outcome and what was
/// printed.
pub(super) async fn follow(fake: &fake_podman::FakePodman) -> (ConcurrentOutcome, String) {
	let display = LogsDisplay::new(false, true);
	let opts = LogsOptions::new(true, None, None, None, false);
	let mut out: Vec<u8> = Vec::new();
	let mut sink = |_stderr: bool, bytes: &[u8]| -> std::io::Result<()> {
		out.extend_from_slice(bytes);
		Ok(())
	};
	let outcome = engine(fake)
		.follow_logs_to("proj-web-1", &opts, &display, &mut sink)
		.await;
	(outcome, String::from_utf8(out).unwrap())
}

#[tokio::test]
async fn a_container_restarted_twice_is_followed_and_each_line_is_printed_once() {
	let logs = AtomicUsize::new(0);
	let inspects = AtomicUsize::new(0);
	let fake = fake_podman::start_replying(move |method, target| {
		if method == "GET" && target.contains("/proj-web-1/logs") {
			// Each stream starts with the last line of the one before it, as a
			// `since` query returns it: that line must not be printed again.
			return FakeReply::ChunkedEnd(match logs.fetch_add(1, Ordering::SeqCst) {
				0 => vec![
					frame("2024-01-01T00:00:01Z a\n"),
					frame("2024-01-01T00:00:02Z b\n"),
				],
				1 => vec![
					frame("2024-01-01T00:00:02Z b\n"),
					frame("2024-01-01T00:00:03Z c\n"),
				],
				2 => vec![
					frame("2024-01-01T00:00:03Z c\n"),
					frame("2024-01-01T00:00:04Z d\n"),
				],
				_ => vec![],
			});
		}
		if method == "GET" && target.contains("/proj-web-1/json") {
			return FakeReply::Body(
				200,
				match inspects.fetch_add(1, Ordering::SeqCst) {
					// The first reading is taken before the first stream opens.
					0 => running(0),
					1 => stopped(1, "always", 0),
					2 => running(1),
					3 => stopped(1, "always", 1),
					4 => running(2),
					_ => stopped(0, "no", 2),
				},
			);
		}
		FakeReply::Body(404, r#"{"message":"not found"}"#.to_string())
	});

	let (outcome, printed) = follow(&fake).await;

	assert!(matches!(outcome, ConcurrentOutcome::Streamed));
	assert_eq!(printed, "a\nb\nc\nd\n");
	let requests = fake.requests.lock().unwrap().clone();
	let streams: Vec<&String> = requests.iter().filter(|r| r.contains("/logs")).collect();
	assert_eq!(streams.len(), 3, "{requests:?}");
	assert!(!streams[0].contains("since="), "{requests:?}");
	assert!(streams[1].contains("since="), "{requests:?}");
	assert!(streams[2].contains("since="), "{requests:?}");
	assert!(
		streams[1..].iter().all(|r| !r.contains("tail=")),
		"{requests:?}"
	);
}

/// A container whose restart policy does not start it again after a clean exit
/// is followed once, and the follow ends with its stream. This guards the end
/// conditions; the restart itself is followed by the test above.
#[tokio::test]
async fn a_restart_policy_that_gives_up_ends_the_follow() {
	let fake = fake_podman::start_replying(move |method, target| {
		if method == "GET" && target.contains("/proj-web-1/logs") {
			return FakeReply::ChunkedEnd(vec![frame("2024-01-01T00:00:01Z a\n")]);
		}
		if method == "GET" && target.contains("/proj-web-1/json") {
			return FakeReply::Body(200, stopped(0, "on-failure", 0));
		}
		FakeReply::Body(404, r#"{"message":"not found"}"#.to_string())
	});

	let (outcome, printed) = follow(&fake).await;

	assert!(matches!(outcome, ConcurrentOutcome::Streamed));
	assert_eq!(printed, "a\n");
	let requests = fake.requests.lock().unwrap().clone();
	assert_eq!(
		requests.iter().filter(|r| r.contains("/logs")).count(),
		1,
		"{requests:?}"
	);
}

/// A container that is removed when its stream ends is not followed again. This
/// guards the end conditions; the restart itself is followed by the test above.
#[tokio::test]
async fn a_container_removed_when_its_stream_ends_ends_the_follow() {
	let fake = fake_podman::start_replying(move |method, target| {
		if method == "GET" && target.contains("/proj-web-1/logs") {
			return FakeReply::ChunkedEnd(vec![frame("2024-01-01T00:00:01Z a\n")]);
		}
		FakeReply::Body(404, r#"{"message":"not found"}"#.to_string())
	});

	let (outcome, printed) = follow(&fake).await;

	assert!(matches!(outcome, ConcurrentOutcome::Streamed));
	assert_eq!(printed, "a\n");
	let requests = fake.requests.lock().unwrap().clone();
	assert_eq!(
		requests.iter().filter(|r| r.contains("/logs")).count(),
		1,
		"{requests:?}"
	);
}

/// A container restarted once and then removed: the follow reads the restart,
/// follows the second stream, and ends when the removed container no longer
/// answers. A follow that stops at its first stream prints only `a`.
#[tokio::test]
async fn a_container_restarted_once_and_then_removed_ends_after_the_second_stream() {
	let logs = AtomicUsize::new(0);
	let inspects = AtomicUsize::new(0);
	let fake = fake_podman::start_replying(move |method, target| {
		if method == "GET" && target.contains("/proj-web-1/logs") {
			return FakeReply::ChunkedEnd(match logs.fetch_add(1, Ordering::SeqCst) {
				0 => vec![frame("2024-01-01T00:00:01Z a\n")],
				_ => vec![frame("2024-01-01T00:00:02Z b\n")],
			});
		}
		if method == "GET" && target.contains("/proj-web-1/json") {
			return match inspects.fetch_add(1, Ordering::SeqCst) {
				0 => FakeReply::Body(200, running(0)),
				1 => FakeReply::Body(200, stopped(1, "always", 0)),
				2 => FakeReply::Body(200, running(1)),
				_ => FakeReply::Body(404, r#"{"message":"not found"}"#.to_string()),
			};
		}
		FakeReply::Body(404, r#"{"message":"not found"}"#.to_string())
	});

	let (outcome, printed) = follow(&fake).await;

	assert!(matches!(outcome, ConcurrentOutcome::Streamed));
	assert_eq!(printed, "a\nb\n");
	let requests = fake.requests.lock().unwrap().clone();
	assert_eq!(
		requests.iter().filter(|r| r.contains("/logs")).count(),
		2,
		"{requests:?}"
	);
}

/// A stream that ends cleanly while its container still runs, as a bound such as
/// `--until` ends it, ends the follow. Without the check on the restart count the
/// follow would open the stream again at once, and again, and never end.
#[tokio::test]
async fn a_stream_that_ends_while_the_container_runs_ends_the_follow() {
	let fake = fake_podman::start_replying(move |method, target| {
		if method == "GET" && target.contains("/proj-web-1/logs") {
			return FakeReply::ChunkedEnd(vec![frame("2024-01-01T00:00:01Z a\n")]);
		}
		if method == "GET" && target.contains("/proj-web-1/json") {
			return FakeReply::Body(200, running(0));
		}
		FakeReply::Body(404, r#"{"message":"not found"}"#.to_string())
	});

	let (outcome, printed) = tokio::time::timeout(Duration::from_secs(10), follow(&fake))
		.await
		.expect("the follow must end when its stream ends while the container runs");

	assert!(matches!(outcome, ConcurrentOutcome::Streamed));
	assert_eq!(printed, "a\n");
	let requests = fake.requests.lock().unwrap().clone();
	assert_eq!(
		requests.iter().filter(|r| r.contains("/logs")).count(),
		1,
		"{requests:?}"
	);
}

/// A container that restarts, whose log cannot be opened again while it runs, is
/// an error: the lines it writes from here on would not be followed, so the exit
/// must not be a clean one.
#[tokio::test]
async fn a_restart_whose_log_cannot_be_reopened_is_an_error() {
	let logs = AtomicUsize::new(0);
	let inspects = AtomicUsize::new(0);
	let fake = fake_podman::start_replying(move |method, target| {
		if method == "GET" && target.contains("/proj-web-1/logs") {
			return match logs.fetch_add(1, Ordering::SeqCst) {
				0 => FakeReply::ChunkedEnd(vec![frame("2024-01-01T00:00:01Z a\n")]),
				_ => FakeReply::Body(500, r#"{"message":"busy"}"#.to_string()),
			};
		}
		if method == "GET" && target.contains("/proj-web-1/json") {
			return FakeReply::Body(
				200,
				match inspects.fetch_add(1, Ordering::SeqCst) {
					0 => running(0),
					1 => stopped(1, "always", 0),
					_ => running(1),
				},
			);
		}
		FakeReply::Body(404, r#"{"message":"not found"}"#.to_string())
	});

	let (outcome, printed) = follow(&fake).await;

	assert!(matches!(outcome, ConcurrentOutcome::Truncated(_)));
	assert_eq!(printed, "a\n");
}

/// A stream that ends cleanly while the container's state cannot be read is an
/// error: the container may still be running, so the follow cannot end as stopped.
#[tokio::test]
async fn a_state_that_cannot_be_read_after_a_stream_ends_is_an_error() {
	let fake = fake_podman::start_replying(move |method, target| {
		if method == "GET" && target.contains("/proj-web-1/logs") {
			return FakeReply::ChunkedEnd(vec![frame("2024-01-01T00:00:01Z a\n")]);
		}
		if method == "GET" && target.contains("/proj-web-1/json") {
			return FakeReply::Body(500, r#"{"message":"busy"}"#.to_string());
		}
		FakeReply::Body(404, r#"{"message":"not found"}"#.to_string())
	});

	let (outcome, printed) = follow(&fake).await;

	assert!(matches!(outcome, ConcurrentOutcome::Truncated(_)));
	assert_eq!(printed, "a\n");
}

/// One multiplexed stderr frame carrying `line`, which has no newline.
fn stderr_frame(line: &str) -> String {
	let length = char::from(u8::try_from(line.len()).unwrap());
	format!("\u{2}\0\0\0\0\0\0{length}{line}")
}

/// A first state read that fails is not a count of zero restarts: the restarts the
/// container reports later are not taken for new ones.
#[tokio::test]
async fn a_failed_first_state_read_does_not_count_old_restarts_as_new() {
	let logs = AtomicUsize::new(0);
	let inspects = AtomicUsize::new(0);
	let fake = fake_podman::start_replying(move |method, target| {
		if method == "GET" && target.contains("/proj-web-1/logs") {
			return FakeReply::ChunkedEnd(match logs.fetch_add(1, Ordering::SeqCst) {
				0 => vec![frame("2024-01-01T00:00:01Z a\n")],
				_ => vec![],
			});
		}
		if method == "GET" && target.contains("/proj-web-1/json") {
			return match inspects.fetch_add(1, Ordering::SeqCst) {
				0 => FakeReply::Body(500, r#"{"message":"busy"}"#.to_string()),
				_ => FakeReply::Body(200, stopped(0, "no", 3)),
			};
		}
		FakeReply::Body(404, r#"{"message":"not found"}"#.to_string())
	});

	let (outcome, printed) = follow(&fake).await;

	assert!(matches!(outcome, ConcurrentOutcome::Streamed));
	assert_eq!(printed, "a\n");
	let requests = fake.requests.lock().unwrap().clone();
	assert_eq!(
		requests.iter().filter(|r| r.contains("/logs")).count(),
		1,
		"{requests:?}"
	);
}

/// A log that cannot be opened before any line was read is an open failure, and
/// it is tried once.
#[tokio::test]
async fn a_log_that_cannot_be_opened_at_first_is_an_open_failure() {
	let fake = fake_podman::start_replying(move |_method, _target| {
		FakeReply::Body(404, r#"{"message":"not found"}"#.to_string())
	});

	let (outcome, printed) = follow(&fake).await;

	assert!(
		matches!(outcome, ConcurrentOutcome::OpenFailed(_)),
		"a container that is not there yet is not a truncated log"
	);
	assert_eq!(printed, "");
	let requests = fake.requests.lock().unwrap().clone();
	assert_eq!(
		requests.iter().filter(|r| r.contains("/logs")).count(),
		1,
		"{requests:?}"
	);
}

/// A sink whose reader has closed ends the follow as streamed, and no further
/// stream is opened for the restart that would follow.
#[tokio::test]
async fn a_closed_output_ends_the_follow_without_another_stream() {
	let fake = fake_podman::start_replying(move |method, target| {
		if method == "GET" && target.contains("/proj-web-1/logs") {
			return FakeReply::ChunkedEnd(vec![
				frame("2024-01-01T00:00:01Z a\n"),
				frame("2024-01-01T00:00:02Z b\n"),
			]);
		}
		if method == "GET" && target.contains("/proj-web-1/json") {
			return FakeReply::Body(200, running(0));
		}
		FakeReply::Body(404, r#"{"message":"not found"}"#.to_string())
	});
	let display = LogsDisplay::new(false, true);
	let opts = LogsOptions::new(true, None, None, None, false);
	let mut sink = |_stderr: bool, _bytes: &[u8]| -> std::io::Result<()> {
		Err(std::io::Error::from(std::io::ErrorKind::BrokenPipe))
	};

	let outcome = engine(&fake)
		.follow_logs_to("proj-web-1", &opts, &display, &mut sink)
		.await;

	assert!(matches!(outcome, ConcurrentOutcome::Streamed));
	let requests = fake.requests.lock().unwrap().clone();
	assert_eq!(
		requests.iter().filter(|r| r.contains("/logs")).count(),
		1,
		"{requests:?}"
	);
}

/// A follow with `--until` keeps that bound when a restart opens its stream again,
/// so the restarted stream does not run past it.
#[tokio::test]
async fn a_restart_keeps_the_until_bound_of_the_follow() {
	let logs = AtomicUsize::new(0);
	let inspects = AtomicUsize::new(0);
	let fake = fake_podman::start_replying(move |method, target| {
		if method == "GET" && target.contains("/proj-web-1/logs") {
			return FakeReply::ChunkedEnd(match logs.fetch_add(1, Ordering::SeqCst) {
				0 => vec![frame("2024-01-01T00:00:01Z a\n")],
				_ => vec![],
			});
		}
		if method == "GET" && target.contains("/proj-web-1/json") {
			return FakeReply::Body(
				200,
				match inspects.fetch_add(1, Ordering::SeqCst) {
					0 => running(0),
					1 => stopped(1, "always", 0),
					2 => running(1),
					_ => stopped(0, "no", 1),
				},
			);
		}
		FakeReply::Body(404, r#"{"message":"not found"}"#.to_string())
	});
	let display = LogsDisplay::new(false, true);
	let opts = LogsOptions::new(
		true,
		None,
		None,
		Some("2024-01-01T00:00:00Z".to_string()),
		false,
	);
	let mut out: Vec<u8> = Vec::new();
	let mut sink = |_stderr: bool, bytes: &[u8]| -> std::io::Result<()> {
		out.extend_from_slice(bytes);
		Ok(())
	};

	let outcome = engine(&fake)
		.follow_logs_to("proj-web-1", &opts, &display, &mut sink)
		.await;

	assert!(matches!(outcome, ConcurrentOutcome::Streamed));
	let requests = fake.requests.lock().unwrap().clone();
	let streams: Vec<&String> = requests.iter().filter(|r| r.contains("/logs")).collect();
	assert_eq!(streams.len(), 2, "{requests:?}");
	assert!(
		streams[1].contains("until=2024-01-01T00%3A00%3A00Z"),
		"{requests:?}"
	);
}

/// A line that is partly written on each channel when the container stops, and
/// that the restarted stream sends again, is printed once on each channel.
#[tokio::test]
async fn a_partial_line_on_each_channel_is_printed_once_across_a_restart() {
	let logs = AtomicUsize::new(0);
	let inspects = AtomicUsize::new(0);
	let fake = fake_podman::start_replying(move |method, target| {
		if method == "GET" && target.contains("/proj-web-1/logs") {
			// Both streams carry the same two unfinished lines, as a `since` query
			// returns them: the newest one on stdout, an older one on stderr.
			let _ = logs.fetch_add(1, Ordering::SeqCst);
			return FakeReply::ChunkedEnd(vec![
				frame("2024-01-01T00:00:02Z out"),
				stderr_frame("2024-01-01T00:00:01Z err"),
			]);
		}
		if method == "GET" && target.contains("/proj-web-1/json") {
			return FakeReply::Body(
				200,
				match inspects.fetch_add(1, Ordering::SeqCst) {
					0 => running(0),
					1 => stopped(1, "always", 0),
					2 => running(1),
					_ => stopped(0, "no", 1),
				},
			);
		}
		FakeReply::Body(404, r#"{"message":"not found"}"#.to_string())
	});

	let (outcome, printed) = follow(&fake).await;

	assert!(matches!(outcome, ConcurrentOutcome::Streamed));
	assert_eq!(printed.matches("out").count(), 1, "{printed:?}");
	assert_eq!(printed.matches("err").count(), 1, "{printed:?}");
}

/// A first state read that fails leaves no count to compare with. A container
/// that is running when its stream ends may have started again unseen, so its
/// output is followed from the last line printed, and the count read then is the
/// baseline: the second stream ends under the same count and the follow ends.
#[tokio::test]
async fn a_running_container_after_a_failed_first_read_is_followed_again() {
	let logs = AtomicUsize::new(0);
	let inspects = AtomicUsize::new(0);
	let fake = fake_podman::start_replying(move |method, target| {
		if method == "GET" && target.contains("/proj-web-1/logs") {
			return FakeReply::ChunkedEnd(match logs.fetch_add(1, Ordering::SeqCst) {
				0 => vec![frame("2024-01-01T00:00:01Z a\n")],
				1 => vec![
					frame("2024-01-01T00:00:01Z a\n"),
					frame("2024-01-01T00:00:02Z b\n"),
				],
				_ => vec![],
			});
		}
		if method == "GET" && target.contains("/proj-web-1/json") {
			return match inspects.fetch_add(1, Ordering::SeqCst) {
				0 => FakeReply::Body(500, r#"{"message":"busy"}"#.to_string()),
				_ => FakeReply::Body(200, running(4)),
			};
		}
		FakeReply::Body(404, r#"{"message":"not found"}"#.to_string())
	});

	let (outcome, printed) = follow(&fake).await;

	assert!(matches!(outcome, ConcurrentOutcome::Streamed));
	assert_eq!(printed, "a\nb\n");
	let requests = fake.requests.lock().unwrap().clone();
	let streams: Vec<&String> = requests.iter().filter(|r| r.contains("/logs")).collect();
	assert_eq!(streams.len(), 2, "{requests:?}");
	assert!(streams[1].contains("since="), "{requests:?}");
}
