//! How a followed log resumes after a restart, and how it ends: the bound a resumed
//! stream starts from, the tail it does not ask for again, a stream cut while the
//! container runs, and a container its policy keeps restarting.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use super::tests::{follow, frame, running, stopped};
use super::ConcurrentOutcome;
use crate::engine::fake_podman::{self, FakeReply};
use crate::engine::query::{LogsDisplay, LogsOptions};
use crate::engine::Engine;

/// The log streams requested of the fake daemon, in the order they were asked for.
fn logs_requests(fake: &fake_podman::FakePodman) -> Vec<String> {
	fake.requests
		.lock()
		.unwrap()
		.iter()
		.filter(|r| r.contains("/logs"))
		.cloned()
		.collect()
}

/// A follow of `proj-web-1` with `opts`, returning what was printed.
async fn follow_with(fake: &fake_podman::FakePodman, opts: &LogsOptions) -> String {
	let display = LogsDisplay::new(false, true);
	let mut out: Vec<u8> = Vec::new();
	let mut sink = |_stderr: bool, bytes: &[u8]| -> std::io::Result<()> {
		out.extend_from_slice(bytes);
		Ok(())
	};
	let _ = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir())
		.follow_logs_to("proj-web-1", opts, &display, &mut sink)
		.await;
	String::from_utf8(out).unwrap()
}

/// The second stream of a restarted container starts after the last line printed,
/// with that line's time percent-encoded.
#[tokio::test]
async fn a_restarted_stream_resumes_after_the_time_of_the_last_line_printed() {
	let logs = AtomicUsize::new(0);
	let inspects = AtomicUsize::new(0);
	let fake = fake_podman::start_replying(move |method, target| {
		if method == "GET" && target.contains("/proj-web-1/logs") {
			return FakeReply::ChunkedEnd(match logs.fetch_add(1, Ordering::SeqCst) {
				0 => vec![frame("2024-01-01T00:00:02Z b\n")],
				_ => vec![],
			});
		}
		if method == "GET" && target.contains("/proj-web-1/json") {
			return FakeReply::Body(
				200,
				match inspects.fetch_add(1, Ordering::SeqCst) {
					0 => running(0),
					_ => running(1),
				},
			);
		}
		FakeReply::Body(404, r#"{"message":"not found"}"#.to_string())
	});
	let (_, printed) = follow(&fake).await;
	assert_eq!(printed, "b\n");
	let streams = logs_requests(&fake);
	assert_eq!(streams.len(), 2, "{streams:?}");
	assert!(
		streams[1].contains("since=2024-01-01T00%3A00%3A02Z"),
		"{streams:?}"
	);
}

/// The tail asked for is sent with the first stream only: a stream that resumes a
/// followed log does not take the last lines again.
#[tokio::test]
async fn a_resumed_stream_does_not_ask_for_the_tail_again() {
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
					_ => running(1),
				},
			);
		}
		FakeReply::Body(404, r#"{"message":"not found"}"#.to_string())
	});
	let opts = LogsOptions::new(true, Some("5".into()), None, None, false);
	let _ = follow_with(&fake, &opts).await;
	let streams = logs_requests(&fake);
	assert_eq!(streams.len(), 2, "{streams:?}");
	assert!(streams[0].contains("tail=5"), "{streams:?}");
	assert!(!streams[1].contains("tail="), "{streams:?}");
}

/// A stream cut between chunks while the container still runs is truncated live
/// output, and the follow says so instead of ending as if the container had stopped.
#[tokio::test]
async fn a_stream_cut_while_the_container_runs_is_truncated() {
	let fake = fake_podman::start_replying(move |method, target| {
		if method == "GET" && target.contains("/proj-web-1/logs") {
			return FakeReply::ChunkedTruncated(vec![frame("2024-01-01T00:00:01Z a\n")]);
		}
		if method == "GET" && target.contains("/proj-web-1/json") {
			return FakeReply::Body(200, running(0));
		}
		FakeReply::Body(404, r#"{"message":"not found"}"#.to_string())
	});
	let (outcome, printed) = follow(&fake).await;
	assert!(
		matches!(outcome, ConcurrentOutcome::Truncated(_)),
		"a cut stream of a running container is truncated"
	);
	assert_eq!(printed, "a\n");
}

/// A container that stops, whose policy restarts it, and whose restart count never
/// rises ends the follow once the wait for a restart is over, with one stream read.
#[tokio::test(start_paused = true)]
async fn a_policy_that_never_restarts_the_container_ends_the_follow_after_the_wait() {
	let fake = fake_podman::start_replying(move |method, target| {
		if method == "GET" && target.contains("/proj-web-1/logs") {
			return FakeReply::ChunkedEnd(vec![]);
		}
		if method == "GET" && target.contains("/proj-web-1/json") {
			return FakeReply::Body(200, stopped(1, "always", 0));
		}
		FakeReply::Body(404, r#"{"message":"not found"}"#.to_string())
	});
	let (outcome, printed) = follow(&fake).await;
	assert!(matches!(outcome, ConcurrentOutcome::Streamed));
	assert_eq!(printed, "");
	assert_eq!(logs_requests(&fake).len(), 1, "{:?}", logs_requests(&fake));
}

fn run_inspect_id(id: &str, status: &str, started_at: &str, restarts: i64) -> String {
	format!(
		r#"{{"Id":"{id}","RestartCount":{restarts},"State":{{"Status":"{status}","StartedAt":"{started_at}"}},"HostConfig":{{"RestartPolicy":{{"Name":"always"}}}}}}"#
	)
}

/// A container stopped and started again by hand, before the wait for a restart is
/// over, is followed again: its restart count does not rise, but its run starts later
/// than the one the stream ended on.
#[tokio::test]
async fn a_container_started_by_hand_after_its_stop_is_followed_again() {
	let logs = AtomicUsize::new(0);
	let inspects = AtomicUsize::new(0);
	let fake = fake_podman::start_replying(move |method, target| {
		if method == "GET" && target.contains("/container-a/logs") {
			return FakeReply::ChunkedEnd(match logs.fetch_add(1, Ordering::SeqCst) {
				0 => vec![frame("2024-01-01T00:00:01Z a\n")],
				_ => vec![],
			});
		}
		if method == "GET" && target.contains("/proj-web-1/json") {
			// The reading before the stream goes by name; libpod answers with the id.
			return FakeReply::Body(
				200,
				run_inspect_id("container-a", "running", "2024-01-01T00:00:00Z", 0),
			);
		}
		if method == "GET" && target.contains("/container-a/json") {
			// One inspect per wait: the first, when the container has stopped, and the
			// next, when it runs again.
			return FakeReply::Body(
				200,
				match inspects.fetch_add(1, Ordering::SeqCst) {
					0 => run_inspect_id("container-a", "exited", "2024-01-01T00:00:00Z", 0),
					_ => run_inspect_id("container-a", "running", "2024-01-01T00:05:00Z", 0),
				},
			);
		}
		FakeReply::Body(404, r#"{"message":"not found"}"#.to_string())
	});
	let (outcome, printed) = follow(&fake).await;
	assert!(
		matches!(outcome, ConcurrentOutcome::Streamed),
		"the follow ends when the started run is not started again"
	);
	assert_eq!(printed, "a\n");
	let streams = logs_requests(&fake);
	assert_eq!(streams.len(), 2, "{streams:?}");
	assert!(
		streams[1].contains("since=2024-01-01T00%3A00%3A01Z"),
		"{streams:?}"
	);
}

#[tokio::test]
async fn a_replacement_after_the_stream_is_not_followed() {
	let logs = Arc::new(AtomicUsize::new(0));
	let stream_opens = Arc::clone(&logs);
	let inspects = AtomicUsize::new(0);
	let fake = fake_podman::start_replying(move |method, target| {
		if method == "GET" && target.contains("/container-a/logs") {
			stream_opens.fetch_add(1, Ordering::SeqCst);
			return FakeReply::ChunkedEnd(vec![frame("2024-01-01T00:00:01Z A\n")]);
		}
		if method == "GET" && target.contains("/proj-web-1/json") {
			return FakeReply::Body(
				200,
				match inspects.fetch_add(1, Ordering::SeqCst) {
					0 => run_inspect_id("container-a", "running", "t0", 0),
					_ => run_inspect_id("container-b", "running", "t1", 0),
				},
			);
		}
		if method == "GET" && target.contains("/container-a/json") {
			return FakeReply::Body(404, r#"{"message":"not found"}"#.to_string());
		}
		if method == "GET" && target.contains("/logs") {
			return FakeReply::ChunkedEnd(vec![frame("2024-01-01T00:00:02Z B\n")]);
		}
		FakeReply::Body(404, r#"{"message":"not found"}"#.to_string())
	});
	let printed = follow_with(&fake, &LogsOptions::new(true, None, None, None, false)).await;
	assert_eq!(printed, "A\n");
	assert_eq!(logs.load(Ordering::SeqCst), 1);
	assert!(!fake
		.requests
		.lock()
		.unwrap()
		.iter()
		.any(|r| r.contains("container-b")));
}

#[tokio::test]
async fn a_restart_reopens_logs_by_the_original_id() {
	let logs = AtomicUsize::new(0);
	let inspects = AtomicUsize::new(0);
	let fake = fake_podman::start_replying(move |method, target| {
		if method == "GET" && target.contains("/container-a/logs") {
			return FakeReply::ChunkedEnd(match logs.fetch_add(1, Ordering::SeqCst) {
				0 => vec![frame("2024-01-01T00:00:01Z A\n")],
				_ => vec![],
			});
		}
		if method == "GET" && target.contains("/proj-web-1/json") {
			return FakeReply::Body(200, run_inspect_id("container-a", "running", "t0", 0));
		}
		if method == "GET" && target.contains("/container-a/json") {
			return FakeReply::Body(
				200,
				match inspects.fetch_add(1, Ordering::SeqCst) {
					0 => run_inspect_id("container-a", "running", "t1", 1),
					_ => run_inspect_id("container-a", "running", "t1", 1),
				},
			);
		}
		if method == "GET" && target.contains("/logs") {
			return FakeReply::ChunkedEnd(vec![frame("2024-01-01T00:00:02Z B\n")]);
		}
		FakeReply::Body(404, r#"{"message":"not found"}"#.to_string())
	});
	let printed = follow_with(&fake, &LogsOptions::new(true, None, None, None, false)).await;
	assert_eq!(printed, "A\n");
	let requests = fake.requests.lock().unwrap();
	assert!(requests.iter().any(|r| r.contains("/container-a/logs")));
	assert!(!requests.iter().any(|r| r.contains("/container-b")));
}

#[tokio::test]
async fn the_same_id_with_a_new_start_time_is_followed_again() {
	let logs = Arc::new(AtomicUsize::new(0));
	let stream_opens = Arc::clone(&logs);
	let inspects = AtomicUsize::new(0);
	let fake = fake_podman::start_replying(move |method, target| {
		if method == "GET" && target.contains("/container-a/logs") {
			return FakeReply::ChunkedEnd(match stream_opens.fetch_add(1, Ordering::SeqCst) {
				0 => vec![frame("2024-01-01T00:00:01Z A\n")],
				_ => vec![],
			});
		}
		if method == "GET"
			&& (target.contains("/proj-web-1/json") || target.contains("/container-a/json"))
		{
			return FakeReply::Body(
				200,
				match inspects.fetch_add(1, Ordering::SeqCst) {
					0 => run_inspect_id("container-a", "running", "t0", 0),
					_ => run_inspect_id("container-a", "running", "t1", 0),
				},
			);
		}
		FakeReply::Body(404, r#"{"message":"not found"}"#.to_string())
	});
	let printed = follow_with(&fake, &LogsOptions::new(true, None, None, None, false)).await;
	assert_eq!(printed, "A\n");
	assert_eq!(logs.load(Ordering::SeqCst), 2);
	assert!(fake
		.requests
		.lock()
		.unwrap()
		.iter()
		.all(|r| !r.contains("/container-b")));
}
