//! The `pre_stop` budget shared by a container's hooks: one deadline for the
//! hooks, and a full budget for the request that follows them.

use std::collections::HashMap;
use std::future::Future;
use std::pin::{pin, Pin};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::task::Poll;
use std::time::{Duration, Instant};

use super::super::hook_fixtures::{hook_host, HookProbe};
use super::super::post_start_daemon::{Hook, Local};
use super::super::restart_fixtures::Listing;
use crate::engine::fake_podman::{self, FakePodman, FakeReply};
use crate::engine::Engine;
use tokio::sync::Notify;

/// How long the test waits in real time for the fake and the operation to settle.
const REAL_BOUND: Duration = Duration::from_secs(1);

fn two_hooks() -> crate::compose::types::ComposeFile {
	crate::parse_str(
		"services:\n  web:\n    image: x\n    pre_stop:\n      - command: sleep 600\n      - command: sleep 600\n",
	)
	.expect("parse")
}

/// How many requests the fake read that contain `needle`.
fn count(fake: &FakePodman, needle: &str) -> usize {
	fake.requests
		.lock()
		.unwrap()
		.iter()
		.filter(|request| request.contains(needle))
		.count()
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

/// Drives `operation` until the hook session is open. It must not end first.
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
				panic!("the operation ended before the hook started: {result:?}");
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

/// A daemon whose hooks start and finish at once, with exit code `exit`.
fn exiting_host(exit: u8) -> FakePodman {
	fake_podman::start_replying(move |method, target| {
		if method == "POST" && target.contains("/exec/") && target.ends_with("/start") {
			return FakeReply::ChunkedEnd(Vec::new());
		}
		if method == "POST" && target.contains("/exec") {
			return FakeReply::Body(200, r#"{"Id":"exec-1"}"#.to_string());
		}
		if method == "GET" && target.contains("/exec/") && target.ends_with("/json") {
			return FakeReply::Body(200, format!(r#"{{"ExitCode":{exit}}}"#));
		}
		FakeReply::Body(200, "{}".to_string())
	})
}

#[tokio::test(start_paused = true)]
async fn pre_stop_stop_shares_one_budget() {
	let logs = Arc::new(Mutex::new(Vec::new()));
	let _guard = tracing::subscriber::set_default(crate::ui::log::capture(logs.clone()));
	// A thread that installs its own capture rebuilds the callsite cache, so a
	// callsite first seen by another test thread still reaches this subscriber.
	tracing::callsite::rebuild_interest_cache();
	let _serial = super::super::LOG_CAPTURE.lock().await;
	let file = two_hooks();
	let hooks = &file.services["web"].pre_stop;
	let names = vec!["proj-web-1".to_string()];
	let ids = HashMap::new();

	// Two hanging hooks share the thirty seconds of a zero grace: the first
	// runs them all, so the second finds nothing left and is skipped.
	let probe = HookProbe::new();
	let fake = hook_host(
		Listing::new(Mutex::new("[]".to_string())),
		probe.clone(),
		None,
	);
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let acted = AtomicBool::new(false);
	let mut op = pin!(engine.stop_one_service(names.clone(), &ids, 0, hooks, &acted));
	until_started(&probe, &mut op).await;
	tokio::time::advance(Duration::from_secs(29)).await;
	stays_pending(&mut op, 50).await;
	tokio::time::advance(Duration::from_secs(1)).await;
	settle(&mut op)
		.await
		.expect("the stop goes on after the hooks");
	assert_eq!(
		count(&fake, "/exec/exec-1/start"),
		1,
		"the second hook must not start"
	);
	assert_eq!(
		count(&fake, "/containers/proj-web-1/stop"),
		1,
		"the stop is sent once"
	);

	// A first hook that exits 1 does not stop the following stop from happening.
	let fake = exiting_host(1);
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let acted = AtomicBool::new(false);
	let mut op = pin!(engine.stop_one_service(names, &ids, 0, hooks, &acted));
	settle(&mut op)
		.await
		.expect("a failing hook does not fail the stop");
	assert_eq!(
		count(&fake, "/containers/proj-web-1/stop"),
		1,
		"the stop still occurs after a failing hook"
	);
}

/// Drives `operation` until the fake has read a request containing `needle`.
async fn until_requested<F: Future>(fake: &FakePodman, needle: &str, operation: &mut Pin<&mut F>) {
	let begun = Instant::now();
	while count(fake, needle) == 0 {
		assert!(
			is_pending(operation).await,
			"the operation ended before the request"
		);
		tokio::task::yield_now().await;
		assert!(begun.elapsed() < REAL_BOUND, "no request arrived: {needle}");
	}
}

fn refused_stop() -> FakeReply {
	FakeReply::Body(500, r#"{"message":"stop refused"}"#.to_string())
}

fn silent_stop() -> FakeReply {
	FakeReply::Silent
}

/// A daemon whose hooks hang as `hook_host` does, whose stop answers `stop`, and
/// whose removal succeeds.
fn hanging_stop_host(probe: HookProbe, stop: fn() -> FakeReply) -> FakePodman {
	fake_podman::start_replying(move |method, target| {
		if method == "POST" && target.contains("/exec/") && target.ends_with("/start") {
			return probe.reply(None);
		}
		if method == "POST" && target.contains("/exec") {
			return FakeReply::Body(200, r#"{"Id":"exec-1"}"#.to_string());
		}
		if method == "GET" && target.contains("/exec/") && target.ends_with("/json") {
			return FakeReply::Body(200, r#"{"ExitCode":0}"#.to_string());
		}
		if method == "POST" && target.contains("/stop") {
			return stop();
		}
		if method == "GET" {
			return FakeReply::Body(404, r#"{"message":"not found"}"#.to_string());
		}
		FakeReply::Body(200, "{}".to_string())
	})
}

#[tokio::test(start_paused = true)]
async fn pre_stop_restart_shares_one_budget() {
	let logs = Arc::new(Mutex::new(Vec::new()));
	let _guard = tracing::subscriber::set_default(crate::ui::log::capture(logs.clone()));
	// A thread that installs its own capture rebuilds the callsite cache, so a
	// callsite first seen by another test thread still reaches this subscriber.
	tracing::callsite::rebuild_interest_cache();
	let _serial = super::super::LOG_CAPTURE.lock().await;
	let file = two_hooks();
	let hooks = &file.services["web"].pre_stop;
	let budget = crate::engine::lifecycle::restart_deadline(0)
		.expect("the restart deadline reads the socket timeout")
		.expect("a zero grace has a finite restart deadline");

	let probe = HookProbe::new();
	let fake = hook_host(
		Listing::new(Mutex::new("[]".to_string())),
		probe.clone(),
		None,
	);
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let acted = AtomicBool::new(false);
	let mut op = pin!(engine.restart_one_service(
		vec!["proj-web-1".to_string()],
		0,
		hooks,
		"Restarted",
		&acted,
	));
	until_started(&probe, &mut op).await;
	tokio::time::advance(budget - Duration::from_secs(1)).await;
	stays_pending(&mut op, 50).await;
	tokio::time::advance(Duration::from_secs(1)).await;
	settle(&mut op)
		.await
		.expect("the restart goes on after the hooks");
	assert_eq!(count(&fake, "/exec/exec-1/start"), 1, "one hook starts");
	assert_eq!(
		count(&fake, "/containers/proj-web-1/restart?timeout=0"),
		1,
		"one restart with timeout=0"
	);
}

#[tokio::test(start_paused = true)]
async fn pre_stop_teardown_shares_one_budget() {
	let logs = Arc::new(Mutex::new(Vec::new()));
	let _guard = tracing::subscriber::set_default(crate::ui::log::capture(logs.clone()));
	// A thread that installs its own capture rebuilds the callsite cache, so a
	// callsite first seen by another test thread still reaches this subscriber.
	tracing::callsite::rebuild_interest_cache();
	let _serial = super::super::LOG_CAPTURE.lock().await;
	let file = two_hooks();
	let hooks = &file.services["web"].pre_stop;

	let probe = HookProbe::new();
	let fake = hanging_stop_host(probe.clone(), refused_stop);
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let mut op = pin!(engine.teardown_one_container("proj-web-1", 0, hooks, false));
	until_started(&probe, &mut op).await;
	tokio::time::advance(Duration::from_secs(29)).await;
	stays_pending(&mut op, 50).await;
	tokio::time::advance(Duration::from_secs(1)).await;
	settle(&mut op)
		.await
		.expect("removal still succeeds after a refused stop");
	assert_eq!(count(&fake, "/exec/exec-1/start"), 1, "one hook starts");
	assert_eq!(count(&fake, "DELETE"), 1, "removal still occurs");
}

#[tokio::test(start_paused = true)]
async fn pre_stop_each_replica_gets_a_fresh_budget() {
	let file = two_hooks();
	let hooks = &file.services["web"].pre_stop;
	let names = vec!["proj-web-1".to_string(), "proj-web-2".to_string()];
	let ids = HashMap::new();

	let probe = HookProbe::new();
	let fake = hook_host(
		Listing::new(Mutex::new("[]".to_string())),
		probe.clone(),
		None,
	);
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let acted = AtomicBool::new(false);
	let began = tokio::time::Instant::now();
	let mut op = pin!(engine.stop_one_service(names, &ids, 0, hooks, &acted));

	// Replica one holds the thirty seconds of its own budget.
	until_started(&probe, &mut op).await;
	tokio::time::advance(Duration::from_secs(29)).await;
	stays_pending(&mut op, 50).await;
	tokio::time::advance(Duration::from_secs(1)).await;

	// Replica two starts with a fresh budget of its own.
	until_started(&probe, &mut op).await;
	tokio::time::advance(Duration::from_secs(29)).await;
	stays_pending(&mut op, 50).await;
	tokio::time::advance(Duration::from_secs(1)).await;

	settle(&mut op).await.expect("both replicas stop");
	assert_eq!(
		count(&fake, "/exec/exec-1/start"),
		2,
		"two hooks start in all"
	);
	assert_eq!(count(&fake, "/containers/proj-web-1/stop"), 1);
	assert_eq!(count(&fake, "/containers/proj-web-2/stop"), 1);
	assert_eq!(began.elapsed(), Duration::from_secs(60));
}

#[tokio::test(start_paused = true)]
async fn pre_stop_request_retains_full_budget() {
	let logs = Arc::new(Mutex::new(Vec::new()));
	let _guard = tracing::subscriber::set_default(crate::ui::log::capture(logs.clone()));
	// A thread that installs its own capture rebuilds the callsite cache, so a
	// callsite first seen by another test thread still reaches this subscriber.
	tracing::callsite::rebuild_interest_cache();
	let _serial = super::super::LOG_CAPTURE.lock().await;
	let file = two_hooks();
	let hooks = &file.services["web"].pre_stop;

	let probe = HookProbe::new();
	let fake = hanging_stop_host(probe.clone(), silent_stop);
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let mut op = pin!(engine.teardown_one_container("proj-web-1", 0, hooks, false));
	until_started(&probe, &mut op).await;
	tokio::time::advance(Duration::from_secs(30)).await;
	until_requested(&fake, "/containers/proj-web-1/stop?timeout=0", &mut op).await;

	// The stop request starts at 30 seconds with its own 30: still pending at 59.
	tokio::time::advance(Duration::from_secs(29)).await;
	stays_pending(&mut op, 50).await;
	tokio::time::advance(Duration::from_secs(1)).await;
	settle(&mut op)
		.await
		.expect("removal proceeds after the stop times out");
	assert_eq!(
		count(&fake, "/exec/exec-1/start"),
		1,
		"the second hook is skipped, so it never starts"
	);
	assert_eq!(
		count(&fake, "/containers/proj-web-1/stop?timeout=0"),
		1,
		"the stop keeps timeout=0"
	);
	assert_eq!(count(&fake, "DELETE"), 1, "removal proceeds");
}

#[tokio::test(start_paused = true)]
async fn pre_stop_unlimited_and_finite_are_distinct() {
	let logs = Arc::new(Mutex::new(Vec::new()));
	let _guard = tracing::subscriber::set_default(crate::ui::log::capture(logs.clone()));
	// A thread that installs its own capture rebuilds the callsite cache, so a
	// callsite first seen by another test thread still reaches this subscriber.
	tracing::callsite::rebuild_interest_cache();
	let _serial = super::super::LOG_CAPTURE.lock().await;
	let file = two_hooks();
	let hooks = &file.services["web"].pre_stop;
	let names = vec!["proj-web-1".to_string()];
	let ids = HashMap::new();

	// Finite: a zero grace gives the thirty-second budget, and the second hook is
	// skipped when it runs out.
	{
		let probe = HookProbe::new();
		let fake = hook_host(
			Listing::new(Mutex::new("[]".to_string())),
			probe.clone(),
			None,
		);
		let engine = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
		let acted = AtomicBool::new(false);
		let mut op = pin!(engine.stop_one_service(names.clone(), &ids, 0, hooks, &acted));
		until_started(&probe, &mut op).await;
		tokio::time::advance(Duration::from_secs(29)).await;
		stays_pending(&mut op, 50).await;
		tokio::time::advance(Duration::from_secs(1)).await;
		settle(&mut op).await.expect("the stop goes on");
		assert_eq!(count(&fake, "/exec/exec-1/start"), 1, "one hook starts");
	}

	// Unlimited: `-1` leaves the hooks uncapped, so nothing is stopped while the
	// first hook still runs past twice the finite budget.
	logs.lock().unwrap().clear();
	let probe = HookProbe::new();
	let fake = hook_host(
		Listing::new(Mutex::new("[]".to_string())),
		probe.clone(),
		None,
	);
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let acted = AtomicBool::new(false);
	let mut op = pin!(engine.stop_one_service(names, &ids, -1, hooks, &acted));
	until_started(&probe, &mut op).await;
	tokio::time::advance(Duration::from_secs(61)).await;
	stays_pending(&mut op, 50).await;
	assert_eq!(
		count(&fake, "/containers/proj-web-1/stop"),
		0,
		"no stop is sent"
	);
}

/// A daemon whose hook hangs, whose restart answers nothing.
fn hanging_restart_host(probe: HookProbe) -> FakePodman {
	fake_podman::start_replying(move |method, target| {
		if method == "POST" && target.contains("/exec/") && target.ends_with("/start") {
			return probe.reply(None);
		}
		if method == "POST" && target.contains("/exec") {
			return FakeReply::Body(200, r#"{"Id":"exec-1"}"#.to_string());
		}
		if method == "GET" && target.contains("/exec/") && target.ends_with("/json") {
			return FakeReply::Body(200, r#"{"ExitCode":0}"#.to_string());
		}
		if method == "POST" && target.contains("/restart") {
			return FakeReply::Silent;
		}
		if method == "GET" {
			return FakeReply::Body(404, r#"{"message":"not found"}"#.to_string());
		}
		FakeReply::Body(200, "{}".to_string())
	})
}

#[tokio::test(start_paused = true)]
async fn pre_stop_restart_request_keeps_its_own_budget() {
	let file = two_hooks();
	let hooks = &file.services["web"].pre_stop;
	let budget = crate::engine::lifecycle::restart_deadline(0)
		.expect("the restart deadline reads the socket timeout")
		.expect("a zero grace has a finite restart deadline");
	let probe = HookProbe::new();
	let fake = hanging_restart_host(probe.clone());
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let acted = AtomicBool::new(false);
	let mut op = pin!(engine.restart_one_service(
		vec!["proj-web-1".to_string()],
		0,
		hooks,
		"Restarted",
		&acted,
	));
	// The hooks use the whole budget; the restart request starts then, with its own.
	until_started(&probe, &mut op).await;
	tokio::time::advance(budget).await;
	until_requested(&fake, "/containers/proj-web-1/restart?timeout=0", &mut op).await;
	tokio::time::advance(budget - Duration::from_secs(1)).await;
	stays_pending(&mut op, 50).await;
	tokio::time::advance(Duration::from_secs(1)).await;
	assert!(
		settle(&mut op).await.is_err(),
		"the silent restart times out at its own deadline"
	);
}

/// Polls `operation` once and reports whether it is still pending.
async fn pending_once<F: Future>(operation: &mut Pin<&mut F>) -> bool {
	std::future::poll_fn(|cx| Poll::Ready(operation.as_mut().poll(cx).is_pending())).await
}

/// Yields until the daemon has read `needle` `count` times, the operation still
/// pending in the meantime.
async fn until_read_n<F: Future>(
	local: &Local,
	needle: &str,
	count: usize,
	operation: &mut Pin<&mut F>,
) {
	let begun = Instant::now();
	while local.count(needle) < count {
		assert!(pending_once(operation).await, "the operation ended early");
		tokio::task::yield_now().await;
		assert!(
			begun.elapsed() < Duration::from_secs(5),
			"the daemon never read {needle}"
		);
	}
}

/// The two `pre_stop` hooks of one replica share one deadline, not one each: the
/// first hook's exec creation is held for twenty of the thirty seconds, so the
/// second hook gets what is left, ten seconds, and the stop goes on at thirty. A
/// fresh budget for it would have ended at fifty.
#[tokio::test(start_paused = true)]
async fn first_hook_creation_spends_the_shared_budget() {
	let file = crate::parse_str(
		"services:\n  web:\n    image: x\n    stop_grace_period: 0s\n    pre_stop:\n      - command: sleep 600\n      - command: sleep 600\n",
	)
	.expect("parse");
	let hooks = &file.services["web"].pre_stop;
	let gate = Arc::new(Notify::new());
	let local = Local::with_hold(
		vec![Hook::Clean, Hook::Clean],
		"[]",
		None,
		None,
		Some(("/containers/proj-web-1/exec", gate.clone())),
	);
	let engine = Engine::with_base_dir(local.client(), "proj".into(), std::env::temp_dir());
	let ids = HashMap::new();
	let acted = AtomicBool::new(false);
	let mut op =
		pin!(engine.stop_one_service(vec!["proj-web-1".to_string()], &ids, 0, hooks, &acted));

	until_read_n(&local, "/containers/proj-web-1/exec", 1, &mut op).await;
	tokio::time::advance(Duration::from_secs(20)).await;
	gate.notify_one();
	until_read_n(&local, "/containers/proj-web-1/exec", 2, &mut op).await;
	tokio::time::advance(Duration::from_secs(9)).await;
	assert!(
		pending_once(&mut op).await,
		"ten seconds of the budget remain at twenty-nine"
	);
	tokio::time::advance(Duration::from_secs(1)).await;
	settle(&mut op)
		.await
		.expect("the stop goes on after the hooks");
	assert_eq!(
		local.count("/containers/proj-web-1/stop"),
		1,
		"the stop is sent at the thirty-second mark"
	);
}
