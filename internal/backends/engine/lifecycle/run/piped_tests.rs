//! `run -i` without a terminal, against the fake server: the attach comes
//! before the start, the input reaches the command and is half-closed, the
//! frames are split by stream, and the exit code and the `--rm` clean-up follow
//! each end of the run.
#![cfg(unix)]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::engine::fake_podman::{self, FakePodman, FakeReply};
use crate::engine::query::InputSource;
use crate::engine::{Engine, RunOptions, RunOverrides};
use crate::error::ComposeError;

const ATTACH_PATH: &str = "/proj-app-run-1/attach";
pub(super) const CONTAINER: &str = "proj-app-run-1";

pub(super) fn compose() -> crate::compose::types::ComposeFile {
	crate::parse_str("services:\n  app:\n    image: img\n").unwrap()
}

pub(super) fn frame(kind: u8, payload: &[u8]) -> Vec<u8> {
	let mut bytes = vec![kind, 0, 0, 0];
	bytes.extend_from_slice(&(payload.len() as u32).to_be_bytes());
	bytes.extend_from_slice(payload);
	bytes
}

/// A frame whose header claims more payload than the session sends before it
/// closes. The client sees the stream end inside a frame, which is the error a
/// cut connection gives. Unix sockets cannot be reset by the fake, so this
/// stands in for the reset.
pub(super) fn cut_frame(kind: u8, payload: &[u8]) -> Vec<u8> {
	let mut bytes = frame(kind, payload);
	bytes[4..8].copy_from_slice(&((payload.len() as u32) + 100).to_be_bytes());
	bytes
}

fn error_body() -> String {
	r#"{"message":"boom"}"#.to_string()
}

/// What the container listing answers.
#[derive(Clone, Copy)]
pub(super) enum Listing {
	/// One container, in this state.
	State(&'static str),
	/// The container is `exited` until the attach opens, and every question
	/// after that gets a 500: a daemon that cannot say whether the container
	/// still runs.
	FailsAfterAttach,
}

/// A fake for a one-off run. The attach is a hijacked session that writes
/// `frames` and records what the client sends; each other step answers its own
/// status: the attach `attach`, the start `start`, the wait `wait` (with `code`
/// on success). The container listing shows one container in `state`.
pub(super) fn fake_full(
	frames: Vec<Vec<u8>>,
	steps: (u16, u16, u16),
	code: i64,
	state: &'static str,
) -> (FakePodman, Arc<Mutex<Vec<u8>>>) {
	fake_full_listing(frames, steps, code, Listing::State(state))
}

/// [`fake_full`] with the container listing given by `listing`.
pub(super) fn fake_full_listing(
	frames: Vec<Vec<u8>>,
	(attach, start, wait): (u16, u16, u16),
	code: i64,
	listing: Listing,
) -> (FakePodman, Arc<Mutex<Vec<u8>>>) {
	let received = Arc::new(Mutex::new(Vec::new()));
	let record = received.clone();
	let (state, fails) = match listing {
		Listing::State(state) => (state, false),
		Listing::FailsAfterAttach => ("exited", true),
	};
	let listed =
		format!(r#"[{{"Id":"cafe","Names":["/{CONTAINER}"],"Image":"img","State":"{state}"}}]"#);
	let seen = Arc::new(AtomicBool::new(false));
	let fake = fake_podman::start_replying(move |method, target| {
		if method == "POST" && target.contains("/attach") {
			seen.store(true, Ordering::SeqCst);
			if attach == 200 {
				FakeReply::Hijacked {
					head: "HTTP/1.1 200 OK\r\nContent-Type: application/vnd.docker.multiplexed-stream\r\n\r\n"
						.to_string(),
					frames: frames.clone(),
					received: record.clone(),
				}
			} else {
				FakeReply::Body(attach, error_body())
			}
		} else if method == "POST" && target.contains("/start") {
			if start == 200 {
				FakeReply::Body(200, String::new())
			} else {
				FakeReply::Body(start, error_body())
			}
		} else if target.contains("/wait") {
			if wait == 200 {
				FakeReply::Body(200, code.to_string())
			} else {
				FakeReply::Body(wait, error_body())
			}
		} else if method == "POST" && target.contains("/containers/create") {
			FakeReply::Body(201, r#"{"Id":"cafe"}"#.to_string())
		} else if method == "DELETE" {
			FakeReply::Body(204, String::new())
		} else if method == "GET" && target.contains("/images/") && target.ends_with("/json") {
			FakeReply::Body(200, r#"{"Id":"sha256:x","RepoDigests":[]}"#.to_string())
		} else if method == "GET" && target.contains("/containers/json") {
			if fails && seen.load(Ordering::SeqCst) {
				FakeReply::Body(500, error_body())
			} else {
				FakeReply::Body(200, listed.clone())
			}
		} else if (method == "POST" && target.contains("/images/pull"))
			|| (method == "GET" && target.contains("/logs"))
		{
			FakeReply::Body(200, String::new())
		} else {
			FakeReply::Body(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	(fake, received)
}

/// A fake for a one-off run whose attach and wait succeed and whose container
/// has stopped.
pub(super) fn fake_run(
	frames: Vec<Vec<u8>>,
	start_status: u16,
	code: i64,
) -> (FakePodman, Arc<Mutex<Vec<u8>>>) {
	fake_full(frames, (200, start_status, 200), code, "exited")
}

pub(super) fn engine(fake: &FakePodman, input: Vec<u8>, interactive: bool) -> Engine {
	let mut e = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir())
		.with_run_overrides(RunOverrides {
			interactive,
			..Default::default()
		});
	e.input = InputSource::Buffer(input);
	e
}

pub(super) fn options(rm: bool) -> RunOptions {
	RunOptions {
		cmd: vec![],
		rm,
		detach: false,
		env_overrides: vec![],
		name_override: Some(CONTAINER.to_string()),
		service_ports: false,
	}
}

/// The position of the first recorded request whose line contains `needle`.
pub(super) fn position(requests: &[String], needle: &str) -> usize {
	requests
		.iter()
		.position(|r| r.contains(needle))
		.unwrap_or_else(|| panic!("no request containing {needle}: {requests:?}"))
}

/// Attach to the fake's container by hand, for the tests that drive the pump.
pub(super) async fn attach(fake: &FakePodman) -> crate::libpod::client::Hijacked {
	fake.client()
		.post_hijack("/v6.2.0/libpod/containers/proj-app-run-1/attach", b"")
		.await
		.unwrap()
}

#[tokio::test]
async fn the_attach_is_requested_before_the_start() {
	let (fake, _) = fake_run(vec![], 200, 0);
	let e = engine(&fake, Vec::new(), true);

	e.run(&compose(), "app", options(false)).await.unwrap();

	let requests = fake.requests.lock().unwrap().clone();
	assert!(
		position(&requests, ATTACH_PATH) < position(&requests, "/start"),
		"the attach must open before the start, got {requests:?}"
	);
	assert!(
		requests
			.iter()
			.any(|r| r.contains(ATTACH_PATH) && r.contains("stdin=1") && r.contains("stream=1")),
		"the attach must ask for the stream and stdin, got {requests:?}"
	);
}

#[tokio::test]
async fn the_input_reaches_the_command_and_is_half_closed() {
	let input = b"hello\nworld\n".to_vec();
	let (fake, received) = fake_run(vec![], 200, 0);
	let e = engine(&fake, input.clone(), true);

	let started = Instant::now();
	e.run(&compose(), "app", options(false)).await.unwrap();

	assert_eq!(*received.lock().unwrap(), input);
	// The fake keeps the session open until the client closes its write half
	// or its five-second budget runs out: finishing sooner means the half-close
	// arrived.
	assert!(
		started.elapsed() < Duration::from_secs(5),
		"the command did not see the end of its input"
	);
}

#[tokio::test]
async fn an_empty_input_ends_the_session_at_once() {
	let (fake, received) = fake_run(vec![frame(1, b"done\n")], 200, 0);
	let e = engine(&fake, Vec::new(), true);

	let started = Instant::now();
	e.run(&compose(), "app", options(false)).await.unwrap();

	assert!(received.lock().unwrap().is_empty());
	assert!(
		started.elapsed() < Duration::from_secs(5),
		"an empty input must half-close at once, not wait for the session budget"
	);
}

#[tokio::test]
async fn stdout_and_stderr_frames_reach_their_own_channels() {
	let (fake, _) = fake_run(
		vec![frame(1, b"out\n"), frame(2, b"err\n"), frame(1, b"more\n")],
		200,
		0,
	);
	let e = engine(&fake, Vec::new(), true);
	let hijacked = attach(&fake).await;
	let mut stdout = Vec::new();
	let mut stderr = Vec::new();

	e.pump_run_into(hijacked, &mut stdout, &mut stderr)
		.await
		.unwrap();

	assert_eq!(stdout, b"out\nmore\n");
	assert_eq!(stderr, b"err\n");
}

#[tokio::test]
async fn a_stream_cut_after_the_command_stopped_is_not_an_error() {
	let (fake, _) = fake_full(
		vec![frame(1, b"out\n"), cut_frame(1, b"par")],
		(200, 200, 200),
		0,
		"exited",
	);
	let e = engine(&fake, Vec::new(), true);
	let hijacked = attach(&fake).await;
	let mut stdout = Vec::new();

	let code = e
		.pump_run_to(hijacked, CONTAINER, &mut stdout, Vec::new())
		.await
		.expect("the command stopped, so the end of its output is not a failure");

	assert_eq!(code, 0);
	assert_eq!(stdout, b"out\n");
}

#[tokio::test]
async fn a_stopped_command_with_a_cut_stream_reports_its_exit_code() {
	let (fake, _) = fake_full(
		vec![frame(1, b"out\n"), cut_frame(1, b"par")],
		(200, 200, 200),
		7,
		"exited",
	);
	let e = engine(&fake, Vec::new(), true);
	let hijacked = attach(&fake).await;
	let mut stdout = Vec::new();

	let code = e
		.pump_run_to(hijacked, CONTAINER, &mut stdout, Vec::new())
		.await
		.expect("the command stopped, so the end of its output is not a failure");

	assert_eq!(code, 7);
	assert_eq!(stdout, b"out\n");
}

#[tokio::test]
async fn a_stream_cut_while_the_command_runs_is_an_error_and_rm_removes_it() {
	let (fake, _) = fake_full(
		vec![frame(1, b"out\n"), cut_frame(1, b"par")],
		(200, 200, 200),
		0,
		"running",
	);
	let e = engine(&fake, Vec::new(), true);

	e.run(&compose(), "app", options(true))
		.await
		.expect_err("the output was cut short while the command ran");

	let requests = fake.requests.lock().unwrap().clone();
	assert!(
		requests.iter().any(|r| r.starts_with("DELETE")),
		"--rm must remove the container after the cut, got {requests:?}"
	);
}

#[tokio::test]
async fn the_exit_code_of_the_command_is_reported() {
	let (fake, _) = fake_run(vec![], 200, 7);
	let e = engine(&fake, Vec::new(), true);

	let err = e
		.run(&compose(), "app", options(false))
		.await
		.expect_err("a non-zero exit code is reported as the run's status");
	assert!(
		matches!(err, ComposeError::RunExited(7)),
		"expected exit 7, got {err:?}"
	);
}

#[tokio::test]
async fn a_failed_start_is_an_error_and_rm_still_removes_the_container() {
	let (fake, _) = fake_run(vec![], 500, 0);
	let e = engine(&fake, Vec::new(), true);

	e.run(&compose(), "app", options(true))
		.await
		.expect_err("the start failed, so the run fails");

	let requests = fake.requests.lock().unwrap().clone();
	assert!(
		requests.iter().any(|r| r.starts_with("DELETE")),
		"--rm must remove the container after a failed start, got {requests:?}"
	);
	assert!(
		!requests.iter().any(|r| r.contains("/wait")),
		"a container that did not start has no exit code to wait for"
	);
}

#[tokio::test]
async fn a_failed_start_without_rm_keeps_the_container() {
	let (fake, _) = fake_run(vec![], 500, 0);
	let e = engine(&fake, Vec::new(), true);

	e.run(&compose(), "app", options(false))
		.await
		.expect_err("the start failed, so the run fails");

	let requests = fake.requests.lock().unwrap().clone();
	assert!(
		!requests.iter().any(|r| r.starts_with("DELETE")),
		"without --rm nothing is removed, got {requests:?}"
	);
}

#[tokio::test]
async fn a_failed_wait_with_rm_is_an_error_and_removes_the_container() {
	let (fake, _) = fake_full(vec![frame(1, b"out\n")], (200, 200, 500), 0, "exited");
	let e = engine(&fake, Vec::new(), true);

	e.run(&compose(), "app", options(true))
		.await
		.expect_err("the exit code could not be read");

	let requests = fake.requests.lock().unwrap().clone();
	assert!(
		requests.iter().any(|r| r.starts_with("DELETE")),
		"--rm must remove the container when the wait fails, got {requests:?}"
	);
}

#[tokio::test]
async fn a_failed_attach_with_rm_removes_the_container_and_starts_nothing() {
	let (fake, _) = fake_full(vec![], (500, 200, 200), 0, "exited");
	let e = engine(&fake, Vec::new(), true);

	e.run(&compose(), "app", options(true))
		.await
		.expect_err("the attach failed, so the run fails");

	let requests = fake.requests.lock().unwrap().clone();
	assert!(
		requests.iter().any(|r| r.starts_with("DELETE")),
		"--rm must remove the container when the attach fails, got {requests:?}"
	);
	assert!(
		!requests.iter().any(|r| r.contains("/start")),
		"nothing is started when the attach fails, got {requests:?}"
	);
}

#[tokio::test]
async fn rm_removes_the_container_after_the_command_ends() {
	let (fake, _) = fake_run(vec![frame(1, b"done\n")], 200, 0);
	let e = engine(&fake, Vec::new(), true);

	e.run(&compose(), "app", options(true)).await.unwrap();

	let requests = fake.requests.lock().unwrap().clone();
	assert!(
		position(&requests, "/wait") < position(&requests, "DELETE"),
		"the removal comes after the exit code is read, got {requests:?}"
	);
}

#[tokio::test]
async fn without_rm_the_container_is_kept_after_the_command_ends() {
	let (fake, _) = fake_run(vec![], 200, 0);
	let e = engine(&fake, Vec::new(), true);

	e.run(&compose(), "app", options(false)).await.unwrap();

	let requests = fake.requests.lock().unwrap().clone();
	assert!(
		!requests.iter().any(|r| r.starts_with("DELETE")),
		"no --rm, no removal, got {requests:?}"
	);
}

#[tokio::test]
async fn without_i_the_run_does_not_attach() {
	let (fake, _) = fake_run(vec![], 200, 0);
	let e = engine(&fake, Vec::new(), false);

	e.run(&compose(), "app", options(false)).await.unwrap();

	let requests = fake.requests.lock().unwrap().clone();
	assert!(
		!requests.iter().any(|r| r.contains("/attach")),
		"without -i nothing is attached, got {requests:?}"
	);
}

/// A writer whose reader has gone: every write is a broken pipe.
struct Closed;

impl tokio::io::AsyncWrite for Closed {
	fn poll_write(
		self: std::pin::Pin<&mut Self>,
		_: &mut std::task::Context<'_>,
		_: &[u8],
	) -> std::task::Poll<std::io::Result<usize>> {
		std::task::Poll::Ready(Err(std::io::ErrorKind::BrokenPipe.into()))
	}

	fn poll_flush(
		self: std::pin::Pin<&mut Self>,
		_: &mut std::task::Context<'_>,
	) -> std::task::Poll<std::io::Result<()>> {
		std::task::Poll::Ready(Ok(()))
	}

	fn poll_shutdown(
		self: std::pin::Pin<&mut Self>,
		_: &mut std::task::Context<'_>,
	) -> std::task::Poll<std::io::Result<()>> {
		std::task::Poll::Ready(Ok(()))
	}
}

#[tokio::test]
async fn a_closed_output_still_reads_the_whole_input() {
	let input = vec![b'i'; 256 * 1024];
	let (fake, received) = fake_run(vec![frame(1, b"x\n"), frame(2, b"y\n")], 200, 0);
	let e = engine(&fake, input.clone(), true);
	let hijacked = attach(&fake).await;

	e.pump_run_into(hijacked, Closed, &mut Vec::new())
		.await
		.expect("a reader that went away is not an error of the pump");

	assert_eq!(*received.lock().unwrap(), input);
}

#[tokio::test]
async fn a_closed_stderr_leaves_stdout_whole_and_reports_the_exit_code() {
	let (fake, _) = fake_run(
		vec![frame(1, b"out\n"), frame(2, b"err\n"), frame(1, b"more\n")],
		200,
		7,
	);
	let e = engine(&fake, Vec::new(), true);
	let hijacked = attach(&fake).await;
	let mut stdout = Vec::new();

	let code = e
		.pump_run_to(hijacked, CONTAINER, &mut stdout, Closed)
		.await
		.expect("a closed stderr is not an error of the run");

	assert_eq!(stdout, b"out\nmore\n");
	assert_eq!(code, 7);
}

#[tokio::test]
async fn a_header_cut_short_after_the_command_stopped_is_not_an_error() {
	let (fake, _) = fake_full(
		vec![frame(1, b"out\n"), vec![1, 0, 0]],
		(200, 200, 200),
		0,
		"exited",
	);
	let e = engine(&fake, Vec::new(), true);
	let hijacked = attach(&fake).await;
	let mut stdout = Vec::new();

	let code = e
		.pump_run_to(hijacked, CONTAINER, &mut stdout, Vec::new())
		.await
		.expect("the command stopped, so a header cut short is not a failure");

	assert_eq!(code, 0);
	assert_eq!(stdout, b"out\n");
}

#[tokio::test]
async fn a_header_cut_short_while_the_command_runs_is_an_error() {
	let (fake, _) = fake_full(vec![vec![1, 0, 0]], (200, 200, 200), 0, "running");
	let e = engine(&fake, Vec::new(), true);
	let hijacked = attach(&fake).await;

	e.pump_run_to(hijacked, CONTAINER, Vec::new(), Vec::new())
		.await
		.expect_err("the output was cut short while the command ran");
}

/// A writer whose disk is full: every write fails.
pub(super) struct Full;

impl tokio::io::AsyncWrite for Full {
	fn poll_write(
		self: std::pin::Pin<&mut Self>,
		_: &mut std::task::Context<'_>,
		_: &[u8],
	) -> std::task::Poll<std::io::Result<usize>> {
		std::task::Poll::Ready(Err(std::io::ErrorKind::StorageFull.into()))
	}

	fn poll_flush(
		self: std::pin::Pin<&mut Self>,
		_: &mut std::task::Context<'_>,
	) -> std::task::Poll<std::io::Result<()>> {
		std::task::Poll::Ready(Ok(()))
	}

	fn poll_shutdown(
		self: std::pin::Pin<&mut Self>,
		_: &mut std::task::Context<'_>,
	) -> std::task::Poll<std::io::Result<()>> {
		std::task::Poll::Ready(Ok(()))
	}
}

#[tokio::test]
async fn a_full_stdout_while_the_command_runs_is_an_error() {
	let (fake, _) = fake_full(vec![frame(1, b"out\n")], (200, 200, 200), 0, "running");
	let e = engine(&fake, Vec::new(), true);
	let hijacked = attach(&fake).await;

	e.pump_run_to(hijacked, CONTAINER, Full, Vec::new())
		.await
		.expect_err("a write that fails with a full disk ends the run as an error");
}

/// Run once with the given `-i` setting and return the debug log it wrote.
async fn debug_log_of_a_run(interactive: bool) -> String {
	let (fake, _) = fake_run(vec![], 200, 0);
	let logs = Arc::new(Mutex::new(Vec::new()));
	let _guard = tracing::subscriber::set_default(crate::ui::log::LineSubscriber::new(
		crate::ui::log::LogFilter::from_env_value(Some("debug"), "info"),
		crate::ui::log::plain_line,
		crate::ui::log::Sink::Buffer(logs.clone()),
	));
	tracing::callsite::rebuild_interest_cache();
	let e = engine(&fake, b"piped\n".to_vec(), interactive);

	e.run(&compose(), "app", options(false)).await.unwrap();

	let text = String::from_utf8(logs.lock().unwrap().clone()).unwrap();
	text
}

#[tokio::test]
async fn the_ignored_stdin_is_named_in_the_debug_log_without_i() {
	let text = debug_log_of_a_run(false).await;

	assert!(
		text.contains("the standard input is ignored because -i was not given"),
		"{text}"
	);
}

#[tokio::test]
async fn the_ignored_stdin_is_not_named_with_i() {
	let text = debug_log_of_a_run(true).await;

	assert!(!text.contains("because -i was not given"), "{text}");
}
