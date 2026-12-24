//! The transport side of a hook's deadline. The budget covers the whole exec
//! operation (creation, the stream, its draining and the inspection), and a
//! transport error ends the hook as an error instead of an exit code.
//!
//! Time is paused. The fake answers over a real socket on the same runtime, so
//! every wait here yields rather than letting the clock run on its own: the
//! operation is pinned locally, and the clock moves only through `advance`.

use std::future::Future;
use std::pin::{pin, Pin};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::task::Poll;
use std::time::{Duration, Instant};

use super::super::hook_fixtures::{hook_host, HookProbe};
use super::super::restart_fixtures::{Listing, CURRENT};
use crate::compose::types::ComposeFile;
use crate::engine::fake_podman::{self, FakePodman, FakeReply};
use crate::engine::Engine;
use crate::error::ComposeError;

/// How long a test waits in real time for the fake and the operation to settle.
const REAL_BOUND: Duration = Duration::from_secs(1);

/// What the fake answers for one exec request.
type Answer = fn() -> FakeReply;

fn ok_create() -> FakeReply {
	FakeReply::Body(200, r#"{"Id":"exec-1"}"#.to_string())
}

fn silent() -> FakeReply {
	FakeReply::Silent
}

fn clean_start() -> FakeReply {
	FakeReply::ChunkedEnd(Vec::new())
}

fn truncated_start() -> FakeReply {
	FakeReply::ChunkedTruncated(Vec::new())
}

fn inspect_zero() -> FakeReply {
	FakeReply::Body(200, r#"{"ExitCode":0}"#.to_string())
}

fn inspect_three() -> FakeReply {
	FakeReply::Body(200, r#"{"ExitCode":3}"#.to_string())
}

/// A daemon whose exec requests answer with the given shapes. The container list
/// is empty and the image is present.
fn exec_host(create: Answer, start: Answer, inspect: Answer) -> FakePodman {
	fake_podman::start_replying(move |method, target| {
		if method == "GET" && target.contains("/containers/json") {
			return FakeReply::Body(200, "[]".to_string());
		}
		if method == "POST" && target.contains("/exec/") && target.ends_with("/start") {
			return start();
		}
		if method == "POST" && target.contains("/exec") {
			return create();
		}
		if method == "GET" && target.contains("/exec/") && target.ends_with("/json") {
			return inspect();
		}
		if method == "GET" && target.contains("/images/") && target.ends_with("/json") {
			return FakeReply::Body(200, format!(r#"{{"Id":"{CURRENT}"}}"#));
		}
		if method == "GET" {
			return FakeReply::Body(404, r#"{"message":"not found"}"#.to_string());
		}
		FakeReply::Body(200, "{}".to_string())
	})
}

fn engine_on(fake: &FakePodman) -> Engine {
	Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir())
}

fn hook_file() -> ComposeFile {
	crate::parse_str("services:\n  web:\n    image: x\n    pre_stop:\n      - command: sleep 600\n")
		.expect("parse")
}

fn requested(fake: &FakePodman, needle: &str) -> bool {
	let seen = fake
		.requests
		.lock()
		.unwrap()
		.iter()
		.any(|request| request.contains(needle));
	seen
}

fn logged(logs: &Arc<Mutex<Vec<u8>>>) -> String {
	String::from_utf8(logs.lock().unwrap().clone()).unwrap()
}

/// Polls `operation` once and reports whether it is still pending.
async fn is_pending<F: Future>(operation: &mut Pin<&mut F>) -> bool {
	std::future::poll_fn(|cx| Poll::Ready(operation.as_mut().poll(cx).is_pending())).await
}

/// Yields `rounds` times, polling the operation each time, and asserts it is
/// still pending at the end.
async fn stays_pending<F: Future>(operation: &mut Pin<&mut F>, rounds: usize) {
	for _ in 0..rounds {
		assert!(
			is_pending(operation).await,
			"the operation ended before its deadline"
		);
		tokio::task::yield_now().await;
	}
}

/// Drives `operation` until the fake's hook session is open. It must not end first.
async fn until_started<F>(probe: &HookProbe, operation: &mut Pin<&mut F>)
where
	F: Future,
	F::Output: std::fmt::Debug,
{
	let begun = Instant::now();
	loop {
		tokio::select! {
			biased;
			() = probe.started.notified() => return,
			result = operation.as_mut() => {
				panic!("hook ended before stream readiness: {result:?}");
			}
			() = tokio::task::yield_now() => {}
		}
		assert!(
			begun.elapsed() < REAL_BOUND,
			"the hook session never opened"
		);
	}
}

/// Drives `operation` until the fake has recorded a request containing `needle`,
/// with the clock still.
async fn until_requested<F: Future>(fake: &FakePodman, needle: &str, operation: &mut Pin<&mut F>) {
	let begun = Instant::now();
	while !requested(fake, needle) {
		assert!(
			is_pending(operation).await,
			"the operation ended before the request"
		);
		tokio::task::yield_now().await;
		assert!(begun.elapsed() < REAL_BOUND, "no request arrived: {needle}");
	}
}

/// Drives `operation` to its end, yielding so the fake's I/O runs, and returns
/// its result.
async fn settle<F: Future>(operation: &mut Pin<&mut F>) -> F::Output {
	let begun = Instant::now();
	loop {
		tokio::select! {
			biased;
			output = operation.as_mut() => return output,
			() = tokio::task::yield_now() => {}
		}
		assert!(begun.elapsed() < REAL_BOUND, "the operation did not end");
	}
}

/// Yields until the fake has seen the client close the session.
async fn closure_seen(probe: &HookProbe) {
	let begun = Instant::now();
	while !probe.peer_closed.load(Ordering::SeqCst) {
		tokio::select! {
			biased;
			() = probe.closed.notified() => {}
			() = tokio::task::yield_now() => {}
		}
		assert!(
			begun.elapsed() < REAL_BOUND,
			"the fake never saw the client close"
		);
	}
}

fn assert_timeout(result: &Result<(), ComposeError>) {
	match result {
		Err(ComposeError::Build(message)) => {
			assert!(message.contains("did not finish within"), "{message}");
		}
		other => panic!("expected the timeout error, got {other:?}"),
	}
}

#[tokio::test(start_paused = true)]
async fn hook_transport_error_is_not_inspected_as_success() {
	let logs = Arc::new(Mutex::new(Vec::new()));
	let _guard = tracing::subscriber::set_default(crate::ui::log::capture(logs.clone()));
	// A thread that installs its own capture rebuilds the callsite cache, so a
	// callsite first seen by another test thread still reaches this subscriber.
	tracing::callsite::rebuild_interest_cache();
	let _serial = super::super::LOG_CAPTURE.lock().await;
	let fake = exec_host(ok_create, truncated_start, inspect_zero);
	let engine = engine_on(&fake);
	let file = hook_file();
	let hook = &file.services["web"].pre_stop[0];

	let mut budgeted = pin!(engine.run_lifecycle_hook_within(
		"proj-web-1",
		hook,
		Some(Duration::from_millis(100)),
	));
	let result = settle(&mut budgeted).await;
	assert!(
		matches!(result, Err(ComposeError::Podman(_))),
		"a broken stream is a transport error: {result:?}"
	);

	let mut unbudgeted = pin!(engine.run_lifecycle_hook_within("proj-web-1", hook, None));
	let result = settle(&mut unbudgeted).await;
	assert!(
		matches!(result, Err(ComposeError::Podman(_))),
		"without a budget the same error: {result:?}"
	);

	assert!(
		!requested(&fake, "/exec/exec-1/json"),
		"a broken stream must not be inspected"
	);
	let text = logged(&logs);
	assert!(!text.contains("abandoned"), "{text}");
}

#[tokio::test(start_paused = true)]
async fn hook_transport_deadline_covers_create() {
	let file = hook_file();
	let hook = &file.services["web"].pre_stop[0];

	// A completed invocation first: create, start and an exit of zero succeed.
	let done = exec_host(ok_create, clean_start, inspect_zero);
	let engine_done = engine_on(&done);
	let mut completed = pin!(engine_done.run_lifecycle_hook_within(
		"proj-web-1",
		hook,
		Some(Duration::from_millis(100)),
	));
	settle(&mut completed)
		.await
		.expect("a completed hook succeeds");

	// Now the create never answers.
	let silent_create = exec_host(silent, clean_start, inspect_zero);
	let engine = engine_on(&silent_create);
	let mut op = pin!(engine.run_lifecycle_hook_within(
		"proj-web-1",
		hook,
		Some(Duration::from_millis(100)),
	));
	until_requested(&silent_create, "/containers/proj-web-1/exec", &mut op).await;
	stays_pending(&mut op, 50).await;
	tokio::time::advance(Duration::from_millis(99)).await;
	stays_pending(&mut op, 50).await;
	tokio::time::advance(Duration::from_millis(1)).await;
	assert_timeout(&settle(&mut op).await);
	assert!(
		!requested(&silent_create, "/exec/exec-1/start"),
		"a create that never answered must not reach the exec start"
	);
}

#[tokio::test(start_paused = true)]
async fn hook_transport_deadline_covers_inspection() {
	let file = hook_file();
	let hook = &file.services["web"].pre_stop[0];

	let silent_inspect = exec_host(ok_create, clean_start, silent);
	let engine = engine_on(&silent_inspect);
	let mut op = pin!(engine.run_lifecycle_hook_within(
		"proj-web-1",
		hook,
		Some(Duration::from_millis(100)),
	));
	until_requested(&silent_inspect, "/exec/exec-1/json", &mut op).await;
	stays_pending(&mut op, 50).await;
	tokio::time::advance(Duration::from_millis(99)).await;
	stays_pending(&mut op, 50).await;
	tokio::time::advance(Duration::from_millis(1)).await;
	assert_timeout(&settle(&mut op).await);

	let three = exec_host(ok_create, clean_start, inspect_three);
	let engine_three = engine_on(&three);
	let mut exited = pin!(engine_three.run_lifecycle_hook_within(
		"proj-web-1",
		hook,
		Some(Duration::from_millis(100)),
	));
	match settle(&mut exited).await {
		Err(ComposeError::Build(message)) => {
			assert!(
				message.contains("lifecycle hook exited with status 3"),
				"{message}"
			);
		}
		other => panic!("expected the exit-status error, got {other:?}"),
	}
}

#[tokio::test(start_paused = true)]
async fn hook_transport_quiet_stream_outlives_five_seconds() {
	let logs = Arc::new(Mutex::new(Vec::new()));
	let _guard = tracing::subscriber::set_default(crate::ui::log::capture(logs.clone()));
	// A thread that installs its own capture rebuilds the callsite cache, so a
	// callsite first seen by another test thread still reaches this subscriber.
	tracing::callsite::rebuild_interest_cache();
	let _serial = super::super::LOG_CAPTURE.lock().await;
	let probe = HookProbe::new();
	let listing = Listing::new(Mutex::new("[]".to_string()));
	let fake = hook_host(listing, probe.clone(), None);
	let engine = engine_on(&fake);
	let file = hook_file();
	let hook = &file.services["web"].pre_stop[0];

	let mut op =
		pin!(engine.run_lifecycle_hook_within("proj-web-1", hook, Some(Duration::from_secs(10)),));
	until_started(&probe, &mut op).await;
	tokio::time::advance(Duration::from_secs(6)).await;
	stays_pending(&mut op, 50).await;
	// The abandonment warning's callsite may be re-registered by a test thread that
	// holds no capture; rebuilding right before it fires keeps this thread's capture.
	tracing::callsite::rebuild_interest_cache();
	tokio::time::advance(Duration::from_secs(4)).await;
	assert_timeout(&settle(&mut op).await);

	let text = logged(&logs);
	assert!(
		text.contains("lifecycle hook in proj-web-1 did not finish within 10.0s; abandoned"),
		"{text}"
	);
}

#[tokio::test(start_paused = true)]
async fn hook_transport_continuous_output_does_not_renew_deadline() {
	let probe = HookProbe::new();
	let listing = Listing::new(Mutex::new("[]".to_string()));
	let fake = hook_host(listing, probe.clone(), Some(Duration::from_millis(1)));
	let engine = engine_on(&fake);
	let file = hook_file();
	let hook = &file.services["web"].pre_stop[0];

	let before = Engine::hook_test_frame_count(false);
	let mut op = pin!(engine.run_lifecycle_hook_within(
		"proj-web-1",
		hook,
		Some(Duration::from_millis(100)),
	));
	until_started(&probe, &mut op).await;
	for _ in 0..99 {
		tokio::time::advance(Duration::from_millis(1)).await;
		for _ in 0..10 {
			assert!(is_pending(&mut op).await, "ended before the deadline");
			tokio::task::yield_now().await;
		}
	}
	assert!(
		Engine::hook_test_frame_count(false) > before,
		"output must have arrived before the deadline"
	);
	tokio::time::advance(Duration::from_millis(1)).await;
	assert_timeout(&settle(&mut op).await);
	assert!(
		!requested(&fake, "/exec/exec-1/json"),
		"a timed-out hook must not be inspected"
	);
}

#[tokio::test(start_paused = true)]
async fn hook_transport_timeout_closes_connection() {
	let probe = HookProbe::new();
	let listing = Listing::new(Mutex::new("[]".to_string()));
	let fake = hook_host(listing, probe.clone(), None);
	let engine = engine_on(&fake);
	let file = hook_file();
	let hook = &file.services["web"].pre_stop[0];

	let mut op = pin!(engine.run_lifecycle_hook_within(
		"proj-web-1",
		hook,
		Some(Duration::from_millis(100)),
	));
	until_started(&probe, &mut op).await;
	tokio::time::advance(Duration::from_millis(100)).await;
	assert_timeout(&settle(&mut op).await);
	closure_seen(&probe).await;
	assert!(probe.peer_closed.load(Ordering::SeqCst));
}

#[tokio::test(start_paused = true)]
async fn hook_transport_never_returning_daemon_times_out_with_its_budget() {
	let fake = fake_podman::hook_never_returns(Arc::new(Mutex::new("[]".to_string())));
	let engine = engine_on(&fake);
	let file = hook_file();
	let hook = &file.services["web"].pre_stop[0];

	let mut op =
		pin!(engine.run_lifecycle_hook_within("proj-web-1", hook, Some(Duration::from_secs(10)),));
	until_requested(&fake, "/exec/exec-1/start", &mut op).await;
	stays_pending(&mut op, 50).await;
	tokio::time::advance(Duration::from_secs(9)).await;
	stays_pending(&mut op, 50).await;
	tokio::time::advance(Duration::from_secs(1)).await;
	let result = settle(&mut op).await;
	assert_timeout(&result);
	assert!(format!("{result:?}").contains("10.0s"), "{result:?}");
}

#[tokio::test(start_paused = true)]
async fn hook_transport_closure_is_seen_while_the_fake_writes() {
	let probe = HookProbe::new();
	let listing = Listing::new(Mutex::new("[]".to_string()));
	let fake = hook_host(listing, probe.clone(), Some(Duration::from_millis(1)));
	let engine = engine_on(&fake);
	let file = hook_file();
	let hook = &file.services["web"].pre_stop[0];

	let mut op = pin!(engine.run_lifecycle_hook_within(
		"proj-web-1",
		hook,
		Some(Duration::from_millis(100)),
	));
	until_started(&probe, &mut op).await;
	// Frames go out every millisecond while the deadline runs down.
	for _ in 0..100 {
		tokio::time::advance(Duration::from_millis(1)).await;
		for _ in 0..10 {
			tokio::task::yield_now().await;
		}
	}
	assert_timeout(&settle(&mut op).await);
	closure_seen(&probe).await;
}
