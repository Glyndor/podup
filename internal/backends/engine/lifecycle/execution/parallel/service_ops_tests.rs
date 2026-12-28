//! The deadlines the per-service lifecycle units carry.
//!
//! Two of them are about how long podup is willing to wait for the daemon.
//!
//! The wait that follows a kill: the Docker compat `/kill` handler blocks on
//! the container when the signal is SIGKILL (or the existence probe 0), and
//! answers once the container has exited or stopped. libpod's handler answers
//! immediately, so podup compensates with a follow-up
//! `wait?condition=stopped` for those signals. That wait used to have no
//! deadline of its own: a daemon that took the request and never answered it
//! left the command waiting forever, with nothing to interrupt it. The kill
//! itself had already been delivered and acknowledged, so the wait is an
//! observation, and an observation that never arrives must not pin the CLI.
//!
//! The deadline a restart carries: the daemon is told how long it may take to
//! stop the container, so the client has to be willing to wait at least that
//! long. The default read timeout cut a restart that was still inside the
//! grace the user or the service asked for.

use crate::engine::fake_podman::{self, FakePodman, FakeReply};
use crate::engine::Engine;
use crate::error::ComposeError;

/// The project's containers: one replica of `web`.
const LIVE: &str = r#"[{"Names":["/proj-web-1"],"State":"running","Labels":{"podup.service":"web","podup.config-hash":"h"}}]"#;

/// A fake whose `wait?condition=stopped` is never answered: the daemon takes
/// the request and stays silent, which is the shape that used to hang the
/// command.
fn silent_daemon() -> FakePodman {
	fake_podman::start_replying(|method, target| {
		if method == "GET" && target.contains("/containers/json") {
			return FakeReply::Body(200, LIVE.to_string());
		}
		if target.contains("/wait") {
			return FakeReply::Silent;
		}
		FakeReply::Body(200, String::new())
	})
}

/// A fake whose restart request is never answered either. The clock is frozen
/// when the request arrives, so the client's own deadline is what ends the
/// wait, and the frozen clock reaches it without the test waiting for it.
fn frozen_daemon() -> FakePodman {
	fake_podman::start_replying(|method, target| {
		if method == "GET" && target.contains("/containers/json") {
			return FakeReply::Body(200, LIVE.to_string());
		}
		if target.contains("/restart") {
			// The listing is already done, so nothing else is waiting on the
			// clock: freezing it here leaves the client's deadline as the only
			// timer, and the runtime advances to it.
			tokio::time::pause();
			return FakeReply::Silent;
		}
		FakeReply::Body(200, String::new())
	})
}

fn file() -> crate::compose::types::ComposeFile {
	crate::parse_str("services:\n  web:\n    image: alpine\n").expect("the fixture parses")
}

/// A service whose shutdown grace is longer than the client's default read
/// timeout.
fn file_with_a_long_grace() -> crate::compose::types::ComposeFile {
	crate::parse_str("services:\n  web:\n    image: alpine\n    stop_grace_period: 180s\n")
		.expect("the fixture parses")
}

fn engine(fake: &FakePodman) -> Engine {
	Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir())
}

/// The wait gives up on its own instead of waiting for the daemon forever.
///
/// The bound is passed in so the test does not have to wait out the
/// production one; what is under test is that the wait ends on its own.
#[tokio::test]
async fn the_wait_after_a_kill_gives_up_on_its_own() {
	let fake = silent_daemon();
	let engine = engine(&fake);

	let outcome = tokio::time::timeout(
		std::time::Duration::from_secs(20),
		engine.wait_after_kill("proj-web-1", std::time::Duration::from_millis(200)),
	)
	.await;

	assert!(
		outcome.is_ok(),
		"the wait must end on its own rather than wait for the daemon forever"
	);
}

/// The command as a whole returns even when the daemon never answers the
/// wait.
///
/// This is the shape a user hits: the signal was delivered, and the command
/// still has to come back.
#[tokio::test]
async fn the_kill_returns_when_the_daemon_never_answers_the_wait() {
	let fake = silent_daemon();
	let engine = engine(&fake);

	let outcome = tokio::time::timeout(
		std::time::Duration::from_secs(30),
		engine.kill(&file(), &[], "SIGKILL"),
	)
	.await;

	assert!(
		outcome.is_ok(),
		"the kill must return even when the daemon never answers the wait"
	);
	assert!(
		outcome.expect("the kill returned").is_ok(),
		"the kill itself succeeded, so the wait must not turn it into a failure"
	);
}

/// A restart waits for the grace it was given.
///
/// The service asks for three minutes of shutdown grace, and the daemon is
/// told so. The client has to wait at least that long too: the default read
/// timeout would report a failure while the restart was still inside the
/// grace the service asked for.
#[tokio::test]
async fn a_restart_waits_for_the_grace_it_was_given() {
	let fake = frozen_daemon();
	let engine = engine(&fake);

	let error = engine
		.restart_with_options(&file_with_a_long_grace(), &["web".to_string()], false)
		.await
		.expect_err("the daemon never answers, so the restart ends in a timeout");

	let message = error.to_string();
	assert!(
		message.contains("210s"),
		"the client must wait for the grace it was given, not the default read \
		 timeout, got: {message}"
	);
}

/// A restart is a stop plus a start, so a short grace must not shrink its
/// deadline below the client's default read timeout (120s).
#[tokio::test]
async fn a_restart_with_a_short_grace_keeps_the_default_deadline() {
	let fake = frozen_daemon();
	let engine = engine(&fake);

	let error = engine
		.restart_with_options(&file(), &["web".to_string()], false)
		.await
		.expect_err("the daemon never answers, so the restart ends in a timeout");

	let message = error.to_string();
	assert!(
		message.contains("120s"),
		"a short grace cut the restart below the default deadline, got: {message}"
	);
}

/// The filter the engine generates: a service carrying the ingress mark.
fn generated_filter() -> crate::compose::types::Service {
	let mut service = crate::compose::types::Service::default();
	service.unknown.insert(
		crate::compose::ingress::MARK.to_string(),
		serde_yaml::Value::Null,
	);
	service
}

/// The log of a filter that printed its listening line, framed as the engine
/// reads it: one stdout frame per line.
fn listening_log() -> fake_podman::FakeReply {
	let body = "{\"event\":\"listening\",\"port\":8080}\n";
	let len = char::from(u8::try_from(body.len()).unwrap());
	fake_podman::FakeReply::ChunkedEnd(vec![format!(
		"\u{1}\u{0}\u{0}\u{0}\u{0}\u{0}\u{0}{len}{body}"
	)])
}

/// A generated filter that `start` finds already restarting: the daemon answers
/// 304, which changed nothing, so the start is a no-op and no settle runs.
#[tokio::test]
async fn a_start_that_answers_304_over_a_crash_looping_filter_returns_the_error() {
	let fake = fake_podman::start(|method, target| {
		if method == "POST" && target.contains("/start") {
			(304, String::new())
		} else if method == "GET" && target.contains("/json") {
			(
				200,
				r#"{"State":{"Status":"restarting","ExitCode":1},"RestartCount":1}"#.to_string(),
			)
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let engine = engine(&fake);
	let service = generated_filter();
	let any_live = std::sync::atomic::AtomicBool::new(false);

	let error = engine
		.start_one_service(vec!["proj-app-ingress-1".to_string()], &service, &any_live)
		.await
		.expect_err("a crash-looping filter must not hide behind a 304 start");
	match error {
		ComposeError::SidecarNotStarted {
			container, reason, ..
		} => {
			assert_eq!(container, "proj-app-ingress-1");
			assert_eq!(reason, "it is restarting (exit code 1)");
		}
		other => panic!("expected SidecarNotStarted, got {other:?}"),
	}
}

#[tokio::test]
async fn a_start_that_answers_304_over_a_running_filter_that_logged_listening_is_ok() {
	let started = "2026-12-27T10:00:00.000000000Z";
	let inspect =
		format!(r#"{{"State":{{"Status":"running","StartedAt":"{started}"}},"RestartCount":0}}"#);
	let fake = fake_podman::start_replying(move |method, target| {
		if method == "POST" && target.contains("/start") {
			fake_podman::FakeReply::Body(304, String::new())
		} else if method == "GET" && target.contains("/json") {
			fake_podman::FakeReply::Body(200, inspect.clone())
		} else if method == "GET" && target.contains("/logs") {
			listening_log()
		} else {
			fake_podman::FakeReply::Body(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let engine = engine(&fake);
	let service = generated_filter();
	let any_live = std::sync::atomic::AtomicBool::new(false);

	engine
		.start_one_service(vec!["proj-app-ingress-1".to_string()], &service, &any_live)
		.await
		.expect("a running filter that logged listening since StartedAt is ready");

	let requests = fake.requests.lock().unwrap().clone();
	assert!(
		requests.iter().any(|r| r.contains("since=")),
		"the log was not read since StartedAt: {requests:?}"
	);
}

/// A generated filter the daemon does not know: the start is answered 404, so
/// there is nothing to settle and nothing to read back.
#[tokio::test]
async fn a_start_of_a_generated_filter_answered_404_is_ok_and_reads_nothing() {
	let fake = fake_podman::start(|_, _| (404, r#"{"message":"not found"}"#.to_string()));
	let engine = engine(&fake);
	let service = generated_filter();
	let any_live = std::sync::atomic::AtomicBool::new(false);

	engine
		.start_one_service(vec!["proj-app-ingress-1".to_string()], &service, &any_live)
		.await
		.expect("a start the daemon does not know is a no-op");

	let requests = fake.requests.lock().unwrap().clone();
	assert!(
		requests
			.iter()
			.all(|r| !r.contains("/json") && !r.contains("/logs")),
		"a missing filter was inspected or its log read: {requests:?}"
	);
}

/// Two replicas: the first restart fails with 500, the second is still sent
/// and restarted, and the first failure is what the caller gets back.
#[tokio::test]
async fn a_restart_whose_first_replica_fails_still_restarts_the_second() {
	let fake = fake_podman::start(|method, target| {
		if method == "POST" && target.contains("/restart") && target.contains("proj-web-1") {
			(500, r#"{"message":"boom"}"#.to_string())
		} else if method == "POST" && target.contains("/restart") {
			(204, String::new())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let engine = engine(&fake);
	let service = crate::compose::types::Service::default();
	let acted = std::sync::atomic::AtomicBool::new(false);

	let error = engine
		.restart_one_service(
			vec!["proj-web-1".to_string(), "proj-web-2".to_string()],
			10,
			&service,
			"Restarted",
			&acted,
		)
		.await
		.expect_err("the first replica's failure is returned");
	assert!(
		matches!(error, ComposeError::Podman(_)),
		"expected the daemon's error, got {error:?}"
	);

	let requests = fake.requests.lock().unwrap().clone();
	let restarts: Vec<&String> = requests.iter().filter(|r| r.contains("/restart")).collect();
	assert_eq!(restarts.len(), 2, "both replicas are sent: {requests:?}");
	assert!(
		restarts.iter().any(|r| r.contains("proj-web-2")),
		"the second replica was not restarted: {requests:?}"
	);
	assert!(
		acted.load(std::sync::atomic::Ordering::Relaxed),
		"the second replica's restart did not count as an action"
	);
}

/// A restart of a generated filter the daemon does not know: 404 is a no-op,
/// so nothing is settled and nothing is read back.
#[tokio::test]
async fn a_restart_of_a_generated_filter_answered_404_is_ok_and_reads_nothing() {
	let fake = fake_podman::start(|_, _| (404, r#"{"message":"not found"}"#.to_string()));
	let engine = engine(&fake);
	let service = generated_filter();
	let acted = std::sync::atomic::AtomicBool::new(false);

	engine
		.restart_one_service(
			vec!["proj-app-ingress-1".to_string()],
			10,
			&service,
			"Restarted",
			&acted,
		)
		.await
		.expect("a restart the daemon does not know is a no-op");

	let requests = fake.requests.lock().unwrap().clone();
	assert!(
		requests
			.iter()
			.all(|r| !r.contains("/json") && !r.contains("/logs")),
		"a missing filter was inspected or its log read: {requests:?}"
	);
}
