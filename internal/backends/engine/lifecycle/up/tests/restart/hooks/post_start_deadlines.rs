//! The `post_start` deadline: one budget for the whole sequence, and the
//! behaviour of required and optional services when it runs out.

use std::collections::HashMap;
use std::future::Future;
use std::pin::{pin, Pin};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::task::Poll;
use std::time::{Duration, Instant};

use tokio::sync::Notify;

use super::super::hook_fixtures::{hook_host, HookProbe};
use super::super::post_start_daemon::{until_signalled, Hook, Local};
use super::super::restart_fixtures::Listing;
use crate::engine::fake_podman::{self, FakePodman, FakeReply};
use crate::engine::Engine;
use crate::error::ComposeError;

/// How long the test waits in real time for the fake and the operation to settle.
const REAL_BOUND: Duration = Duration::from_secs(1);

/// A daemon whose exec succeeds at once: create, a clean start and an exit of zero.
fn succeeding_host() -> FakePodman {
	fake_podman::start_replying(|method, target| {
		if method == "POST" && target.contains("/exec/") && target.ends_with("/start") {
			return FakeReply::ChunkedEnd(Vec::new());
		}
		if method == "POST" && target.contains("/exec") {
			return FakeReply::Body(200, r#"{"Id":"exec-1"}"#.to_string());
		}
		if method == "GET" && target.contains("/exec/") && target.ends_with("/json") {
			return FakeReply::Body(200, r#"{"ExitCode":0}"#.to_string());
		}
		FakeReply::Body(404, r#"{"message":"not found"}"#.to_string())
	})
}

fn web_file() -> crate::compose::types::ComposeFile {
	crate::parse_str(
		"services:\n  web:\n    image: x\n    post_start:\n      - command: sleep 600\n",
	)
	.expect("parse")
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

/// Drives `operation` to its end, yielding so the fake's I/O runs.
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

fn assert_timeout(result: &Result<(), ComposeError>) {
	match result {
		Err(ComposeError::Build(message)) => {
			assert!(message.contains("did not finish within"), "{message}");
		}
		other => panic!("expected the timeout error, got {other:?}"),
	}
}

#[tokio::test(start_paused = true)]
async fn post_start_default_stop_budget() {
	let logs = Arc::new(Mutex::new(Vec::new()));
	let _guard = tracing::subscriber::set_default(crate::ui::log::capture(logs.clone()));
	// A thread that installs its own capture rebuilds the callsite cache, so a
	// callsite first seen by another test thread still reaches this subscriber.
	tracing::callsite::rebuild_interest_cache();
	let _serial = super::super::LOG_CAPTURE.lock().await;
	let file = web_file();
	let service = &file.services["web"];

	let ok = succeeding_host();
	let engine_ok = Engine::with_base_dir(ok.client(), "proj".into(), std::env::temp_dir());
	let mut completed = pin!(engine_ok.run_post_start_hooks("proj-web-1", service));
	settle(&mut completed)
		.await
		.expect("an immediate success is Ok");

	let probe = HookProbe::new();
	let listing = Listing::new(Mutex::new("[]".to_string()));
	let hanging = hook_host(listing, probe.clone(), None);
	let engine = Engine::with_base_dir(hanging.client(), "proj".into(), std::env::temp_dir());
	let mut op = pin!(engine.run_post_start_hooks("proj-web-1", service));
	until_started(&probe, &mut op).await;
	tokio::time::advance(Duration::from_secs(39)).await;
	stays_pending(&mut op, 50).await;
	tokio::time::advance(Duration::from_secs(1)).await;
	assert_timeout(&settle(&mut op).await);

	let text = String::from_utf8(logs.lock().unwrap().clone()).unwrap();
	assert!(
		text.contains("lifecycle hook in proj-web-1 did not finish within 40.0s; abandoned"),
		"{text}"
	);
}

/// A project whose `db` has two `post_start` hooks, the first of which hangs, and
/// whose `web` depends on it; `optional` makes that dependency `required: false`.
fn startup_file(optional: bool) -> crate::compose::types::ComposeFile {
	let required = if optional {
		"        required: false\n"
	} else {
		""
	};
	let yaml = format!(
		"services:\n  db:\n    image: img-db\n    stop_grace_period: 0s\n    post_start:\n      - command: hang\n      - command: later\n  web:\n    image: img-web\n    depends_on:\n      db:\n        condition: service_started\n{required}"
	);
	crate::parse_str(&yaml).expect("parse")
}

#[tokio::test(start_paused = true)]
async fn post_start_uses_service_grace_and_override() {
	let file = crate::parse_str(
		"services:\n  web:\n    image: x\n    stop_grace_period: 2s\n    healthcheck:\n      test: [\"CMD\", \"true\"]\n      interval: 1s\n    post_start:\n      - command: sleep 600\n",
	)
	.expect("parse");
	let service = &file.services["web"];

	// The service's own grace of 2 seconds, plus 30, expires at 32.
	let local = Local::start(vec![Hook::Hang]);
	let engine = Engine::with_base_dir(local.client(), "proj".into(), std::env::temp_dir());
	let mut op = pin!(engine.run_post_start_hooks("proj-web-1", service));
	until_signalled(&local.started(1), &mut op).await;
	tokio::time::advance(Duration::from_secs(31)).await;
	stays_pending(&mut op, 50).await;
	tokio::time::advance(Duration::from_secs(1)).await;
	assert_timeout(&settle(&mut op).await);

	// An explicit `-t 0` replaces the grace: 0 plus 30 expires at 30.
	let local = Local::start(vec![Hook::Hang]);
	let mut engine = Engine::with_base_dir(local.client(), "proj".into(), std::env::temp_dir());
	engine.stop_timeout = Some(0);
	let mut op = pin!(engine.run_post_start_hooks("proj-web-1", service));
	until_signalled(&local.started(1), &mut op).await;
	tokio::time::advance(Duration::from_secs(29)).await;
	stays_pending(&mut op, 50).await;
	tokio::time::advance(Duration::from_secs(1)).await;
	assert_timeout(&settle(&mut op).await);
}

#[tokio::test(start_paused = true)]
async fn post_start_sequence_shares_budget() {
	let file = crate::parse_str(
		"services:\n  web:\n    image: x\n    stop_grace_period: 0s\n    post_start:\n      - command: first\n      - command: second\n      - command: third\n",
	)
	.expect("parse");
	let service = &file.services["web"];

	// The first hook answers at 20 seconds, the second hangs, the third must never start.
	let gate = Arc::new(Notify::new());
	let local = Local::start(vec![Hook::Gated(gate.clone()), Hook::Hang, Hook::Clean]);
	let engine = Engine::with_base_dir(local.client(), "proj".into(), std::env::temp_dir());
	let mut op = pin!(engine.run_post_start_hooks("proj-web-1", service));
	until_signalled(&local.started(1), &mut op).await;
	tokio::time::advance(Duration::from_secs(20)).await;
	stays_pending(&mut op, 50).await;
	gate.notify_one();
	until_signalled(&local.started(2), &mut op).await;
	// The second hook has ten of the thirty seconds left: pending at 29, expired at 30.
	tokio::time::advance(Duration::from_secs(9)).await;
	stays_pending(&mut op, 50).await;
	tokio::time::advance(Duration::from_secs(1)).await;
	assert_timeout(&settle(&mut op).await);
	assert_eq!(local.execs(), 2, "a third hook must never start");
}

#[tokio::test(start_paused = true)]
async fn post_start_unlimited_differs_from_finite() {
	let logs = Arc::new(Mutex::new(Vec::new()));
	let _guard = tracing::subscriber::set_default(crate::ui::log::capture(logs.clone()));
	// A thread that installs its own capture rebuilds the callsite cache, so a
	// callsite first seen by another test thread still reaches this subscriber.
	tracing::callsite::rebuild_interest_cache();
	let _serial = super::super::LOG_CAPTURE.lock().await;
	let file = crate::parse_str(
		"services:\n  web:\n    image: x\n    stop_grace_period: 0s\n    post_start:\n      - command: hang\n",
	)
	.expect("parse");
	let service = &file.services["web"];

	// Finite: grace zero plus 30 expires at 30.
	{
		let local = Local::start(vec![Hook::Hang]);
		let engine = Engine::with_base_dir(local.client(), "proj".into(), std::env::temp_dir());
		let mut op = pin!(engine.run_post_start_hooks("proj-web-1", service));
		until_signalled(&local.started(1), &mut op).await;
		tokio::time::advance(Duration::from_secs(29)).await;
		stays_pending(&mut op, 50).await;
		tokio::time::advance(Duration::from_secs(1)).await;
		assert_timeout(&settle(&mut op).await);
	}

	// The finite run's own warning must not count against the unlimited run.
	logs.lock().unwrap().clear();

	// Unlimited: `-1` leaves the same sequence uncapped, so it outlives 90 seconds.
	let local = Local::start(vec![Hook::Hang]);
	let mut engine = Engine::with_base_dir(local.client(), "proj".into(), std::env::temp_dir());
	engine.stop_timeout = Some(-1);
	let mut op = pin!(engine.run_post_start_hooks("proj-web-1", service));
	until_signalled(&local.started(1), &mut op).await;
	tokio::time::advance(Duration::from_secs(90)).await;
	stays_pending(&mut op, 50).await;
	assert!(
		!local.requested("/exec/exec-1/json"),
		"an unlimited hook still running is not inspected"
	);
	let text = String::from_utf8(logs.lock().unwrap().clone()).unwrap();
	assert!(!text.contains("abandoned"), "{text}");
}

#[tokio::test(start_paused = true)]
async fn post_start_timeout_blocks_required_startup() {
	let local = Local::start(vec![Hook::Hang, Hook::Clean]);
	let engine = Engine::with_base_dir(local.client(), "proj".into(), std::env::temp_dir());
	let file = startup_file(false);
	let mut up = pin!(engine.up_with_options(&file, false, &[], &[], false, false, false, false));
	until_signalled(&local.started(1), &mut up).await;
	tokio::time::advance(Duration::from_secs(29)).await;
	stays_pending(&mut up, 50).await;
	tokio::time::advance(Duration::from_secs(1)).await;
	let err = settle(&mut up)
		.await
		.expect_err("a required dependency's hook timeout fails up");
	assert!(matches!(err, ComposeError::Build(_)), "{err}");
	assert!(err.to_string().contains("did not finish within"), "{err}");
	assert!(local.requested("/proj-db-1/start"), "db starts");
	assert!(!local.requested("/proj-web-1/start"), "web must not start");
	assert!(!local.bodied("proj-web-1"), "web must not be created");
	assert_eq!(local.execs(), 1, "db's later hook must not start");
}

#[tokio::test(start_paused = true)]
async fn post_start_optional_timeout_releases_startup() {
	let local = Local::start(vec![Hook::Hang, Hook::Clean]);
	let engine = Engine::with_base_dir(local.client(), "proj".into(), std::env::temp_dir());
	let file = startup_file(true);
	let mut up = pin!(engine.up_with_options(&file, false, &[], &[], false, false, false, false));
	until_signalled(&local.started(1), &mut up).await;
	tokio::time::advance(Duration::from_secs(29)).await;
	stays_pending(&mut up, 50).await;
	tokio::time::advance(Duration::from_secs(1)).await;
	settle(&mut up)
		.await
		.expect("an optional dependency's hook timeout releases startup");
	assert!(local.requested("/proj-web-1/start"), "web starts");
	assert_eq!(local.execs(), 1, "db's later hook must not start");
}

#[tokio::test(start_paused = true)]
async fn pre_stop_second_hook_gets_only_what_is_left() {
	let file = crate::parse_str(
		"services:\n  web:\n    image: x\n    pre_stop:\n      - command: first\n      - command: second\n",
	)
	.expect("parse");
	let hooks = &file.services["web"].pre_stop;
	// The first hook answers at ten seconds; the second never returns. Thirty
	// seconds is the whole budget, so the second starts with twenty and is
	// abandoned at thirty.
	let gate = Arc::new(Notify::new());
	let local = Local::start(vec![Hook::Gated(gate.clone()), Hook::Hang]);
	let engine = Engine::with_base_dir(local.client(), "proj".into(), std::env::temp_dir());
	let ids = HashMap::new();
	let acted = AtomicBool::new(false);
	let mut op =
		pin!(engine.stop_one_service(vec!["proj-web-1".to_string()], &ids, 0, hooks, &acted,));
	until_signalled(&local.started(1), &mut op).await;
	tokio::time::advance(Duration::from_secs(10)).await;
	gate.notify_one();
	until_signalled(&local.started(2), &mut op).await;
	tokio::time::advance(Duration::from_secs(19)).await;
	stays_pending(&mut op, 50).await;
	tokio::time::advance(Duration::from_secs(1)).await;
	settle(&mut op)
		.await
		.expect("the stop goes on once the second hook is abandoned");
	assert_eq!(local.execs(), 2, "the second hook does start");
}

#[tokio::test(start_paused = true)]
async fn post_start_silent_create_hits_the_sequence_budget() {
	let file = crate::parse_str(
		"services:\n  web:\n    image: x\n    stop_grace_period: 0s\n    post_start:\n      - command: check\n",
	)
	.expect("parse");
	let service = &file.services["web"];
	// Exec creation never answers: the hook's budget covers it, so no start is ever sent.
	let fake = fake_podman::start_replying(|method, target| {
		if method == "POST" && target.ends_with("/exec") {
			return FakeReply::Silent;
		}
		FakeReply::Body(200, "{}".to_string())
	});
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let mut op = pin!(engine.run_post_start_hooks("proj-web-1", service));
	for _ in 0..100 {
		if fake
			.requests
			.lock()
			.unwrap()
			.iter()
			.any(|r| r.contains("/exec"))
		{
			break;
		}
		stays_pending(&mut op, 1).await;
	}
	tokio::time::advance(Duration::from_secs(29)).await;
	stays_pending(&mut op, 50).await;
	tokio::time::advance(Duration::from_secs(1)).await;
	assert_timeout(&settle(&mut op).await);
	assert!(
		!fake
			.requests
			.lock()
			.unwrap()
			.iter()
			.any(|r| r.contains("/exec/") && r.ends_with("/start")),
		"no exec start is sent after a silent create"
	);
}
