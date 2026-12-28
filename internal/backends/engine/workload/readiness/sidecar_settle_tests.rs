use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::super::super::stability::STABILITY_WINDOW;
use super::super::{Origin, SIDECAR_READY_BOUND};
use crate::compose::types::Service;
use crate::engine::fake_podman::{self, FakePodman, FakeReply};
use crate::engine::Engine;
use crate::error::ComposeError;

const NAME: &str = "proj-app-ingress-1";
const STARTED: &str = "2026-12-27T10:00:00Z";
const SHORT: Duration = Duration::from_millis(150);

fn sidecar() -> Service {
	let mut service = Service::default();
	service.unknown.insert(
		crate::compose::ingress::MARK.to_string(),
		serde_yaml::Value::Null,
	);
	service
}

fn running(restarts: i64) -> FakeReply {
	FakeReply::Body(
		200,
		format!(
			r#"{{"State":{{"Status":"running","StartedAt":"{STARTED}"}},"RestartCount":{restarts}}}"#
		),
	)
}

fn exited(code: i64) -> FakeReply {
	FakeReply::Body(
		200,
		format!(
			r#"{{"State":{{"Status":"exited","ExitCode":{code},"StartedAt":"{STARTED}"}},"RestartCount":0}}"#
		),
	)
}

fn not_found() -> FakeReply {
	FakeReply::Body(404, r#"{"message":"not found"}"#.into())
}

/// Log lines as the engine frames them: one stdout frame per line.
fn log(lines: &[&str]) -> FakeReply {
	let chunks = lines
		.iter()
		.map(|line| {
			let body = format!("{line}\n");
			let len = char::from(u8::try_from(body.len()).unwrap());
			format!("\u{1}\u{0}\u{0}\u{0}\u{0}\u{0}\u{0}{len}{body}")
		})
		.collect();
	FakeReply::ChunkedEnd(chunks)
}

fn since_of(start: &str) -> String {
	format!("since={}", crate::libpod::urlencoded(start))
}

fn is_inspect(target: &str) -> bool {
	target.ends_with("/json")
}

fn engine_with<F>(respond: F) -> (FakePodman, Engine)
where
	F: Fn(&str, &str) -> FakeReply + Send + Sync + 'static,
{
	let fake = fake_podman::start_replying(respond);
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	(fake, engine)
}

#[tokio::test]
async fn a_sidecar_that_never_leaves_created_fails_within_the_bound_with_the_container_named() {
	let (_fake, engine) = engine_with(|_, _| {
		FakeReply::Body(
			200,
			r#"{"State":{"Status":"created"},"RestartCount":0}"#.into(),
		)
	});
	let started = Instant::now();
	let err = engine
		.settle_sidecar_within(NAME, &sidecar(), Origin::StartedNow, SHORT)
		.await
		.unwrap_err();
	assert!(started.elapsed() < Duration::from_secs(5));
	assert!(matches!(
		err,
		ComposeError::SidecarNotReady { ref container, .. } if container == NAME
	));
}

#[tokio::test]
async fn a_sidecar_that_exited_fails_at_once_naming_the_container() {
	let (_fake, engine) = engine_with(|_, target| {
		if is_inspect(target) {
			exited(1)
		} else {
			not_found()
		}
	});
	let err = engine
		.settle_sidecar_within(NAME, &sidecar(), Origin::StartedNow, SHORT)
		.await
		.unwrap_err();
	assert!(matches!(
		err,
		ComposeError::SidecarNotStarted { ref container, .. } if container == NAME
	));
}

#[tokio::test]
async fn an_ordinary_service_is_not_read_at_all() {
	let (fake, engine) = engine_with(|_, _| not_found());
	engine
		.settle_sidecar_within("proj-app-1", &Service::default(), Origin::StartedNow, SHORT)
		.await
		.unwrap();
	assert!(fake.requests.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_started_sidecar_whose_log_says_listening_is_ready_without_the_window() {
	let (_fake, engine) = engine_with(|_, target| {
		if is_inspect(target) {
			running(0)
		} else if target.contains(&since_of(STARTED)) {
			log(&[r#"{"event":"listening","port":8080}"#])
		} else {
			not_found()
		}
	});
	let started = Instant::now();
	engine
		.settle_sidecar_within(NAME, &sidecar(), Origin::StartedNow, SIDECAR_READY_BOUND)
		.await
		.unwrap();
	assert!(started.elapsed() < STABILITY_WINDOW);
}

#[tokio::test]
async fn an_already_running_sidecar_is_accepted_at_once_with_its_old_restarts_and_no_log() {
	let (fake, engine) = engine_with(|_, _| running(2));
	engine
		.settle_sidecar_within(
			NAME,
			&sidecar(),
			Origin::AlreadyRunning,
			SIDECAR_READY_BOUND,
		)
		.await
		.unwrap();
	assert!(!fake
		.requests
		.lock()
		.unwrap()
		.iter()
		.any(|r| r.contains("/logs")));
}

#[tokio::test]
async fn a_started_sidecar_with_restarts_from_before_is_not_failed_for_them() {
	let (_fake, engine) = engine_with(|_, target| {
		if is_inspect(target) {
			running(2)
		} else {
			log(&[r#"{"event":"listening"}"#])
		}
	});
	engine
		.settle_sidecar_within(NAME, &sidecar(), Origin::StartedNow, SIDECAR_READY_BOUND)
		.await
		.unwrap();
}

#[tokio::test]
async fn a_sidecar_that_is_running_then_exits_with_2_during_startup_fails_with_its_log_tail() {
	let calls = Arc::new(AtomicUsize::new(0));
	let (_fake, engine) = engine_with(move |_, target| {
		if is_inspect(target) {
			if calls.fetch_add(1, Ordering::SeqCst) == 0 {
				running(0)
			} else {
				exited(2)
			}
		} else {
			log(&["boom"])
		}
	});
	let err = engine
		.settle_sidecar_within(NAME, &sidecar(), Origin::StartedNow, SIDECAR_READY_BOUND)
		.await
		.unwrap_err();
	match err {
		ComposeError::SidecarNotStarted { reason, tail, .. } => {
			assert!(reason.contains("exit code 2"), "{reason}");
			assert_eq!(tail, vec!["boom".to_string()]);
		}
		other => panic!("expected SidecarNotStarted, got {other:?}"),
	}
}

#[tokio::test]
async fn a_restart_between_the_first_look_and_a_later_one_fails() {
	let calls = Arc::new(AtomicUsize::new(0));
	let (_fake, engine) = engine_with(move |_, target| {
		if is_inspect(target) {
			if calls.fetch_add(1, Ordering::SeqCst) == 0 {
				running(2)
			} else {
				running(3)
			}
		} else {
			not_found()
		}
	});
	let err = engine
		.settle_sidecar_within(NAME, &sidecar(), Origin::StartedNow, SIDECAR_READY_BOUND)
		.await
		.unwrap_err();
	assert!(matches!(
		err,
		ComposeError::SidecarNotStarted { ref reason, .. } if reason.contains("restarted 1 time(s)")
	));
}

#[tokio::test]
async fn an_inspect_that_stalls_in_its_headers_is_not_ready_within_the_bound() {
	let (_fake, engine) = engine_with(|_, _| FakeReply::Silent);
	let started = Instant::now();
	let err = engine
		.settle_sidecar_within(NAME, &sidecar(), Origin::StartedNow, SHORT)
		.await
		.unwrap_err();
	assert!(started.elapsed() < Duration::from_secs(4));
	assert!(matches!(err, ComposeError::SidecarNotReady { .. }));
}

#[tokio::test]
async fn a_failure_near_the_deadline_with_a_stalled_log_keeps_the_failure() {
	let (_fake, engine) = engine_with(|_, target| {
		if is_inspect(target) {
			exited(1)
		} else {
			FakeReply::Silent
		}
	});
	let started = Instant::now();
	let err = engine
		.settle_sidecar_within(NAME, &sidecar(), Origin::StartedNow, SHORT)
		.await
		.unwrap_err();
	assert!(started.elapsed() < Duration::from_secs(3));
	assert!(matches!(err, ComposeError::SidecarNotStarted { .. }));
}

#[tokio::test]
async fn an_old_listening_line_does_not_make_a_new_start_ready_before_the_window() {
	let (_fake, engine) = engine_with(|_, target| {
		if is_inspect(target) {
			running(0)
		} else if target.contains(&since_of(STARTED)) {
			not_found()
		} else {
			log(&[r#"{"event":"listening","port":8080}"#])
		}
	});
	let started = Instant::now();
	engine
		.settle_sidecar_within(NAME, &sidecar(), Origin::StartedNow, SIDECAR_READY_BOUND)
		.await
		.unwrap();
	assert!(started.elapsed() >= STABILITY_WINDOW);
}

#[tokio::test]
async fn a_sidecar_with_its_log_off_is_ready_after_the_window_while_running() {
	let (_fake, engine) = engine_with(|_, target| {
		if is_inspect(target) {
			running(0)
		} else {
			not_found()
		}
	});
	let started = Instant::now();
	engine
		.settle_sidecar_within(NAME, &sidecar(), Origin::StartedNow, SIDECAR_READY_BOUND)
		.await
		.unwrap();
	assert!(started.elapsed() >= STABILITY_WINDOW);
}

#[tokio::test]
async fn a_sidecar_that_exits_inside_the_window_fails_before_it_ends() {
	let begun = Instant::now();
	let (_fake, engine) = engine_with(move |_, target| {
		if is_inspect(target) {
			if begun.elapsed() < Duration::from_secs(2) {
				running(0)
			} else {
				exited(1)
			}
		} else {
			not_found()
		}
	});
	let err = engine
		.settle_sidecar_within(NAME, &sidecar(), Origin::StartedNow, SIDECAR_READY_BOUND)
		.await
		.unwrap_err();
	assert!(begun.elapsed() < STABILITY_WINDOW);
	assert!(matches!(err, ComposeError::SidecarNotStarted { .. }));
}

#[tokio::test]
async fn control_characters_in_a_failed_sidecars_log_are_escaped_in_the_tail() {
	let (_fake, engine) = engine_with(|_, target| {
		if is_inspect(target) {
			exited(1)
		} else {
			log(&["\u{1b}[31mboom"])
		}
	});
	let err = engine
		.settle_sidecar_within(NAME, &sidecar(), Origin::StartedNow, SHORT)
		.await
		.unwrap_err();
	match err {
		ComposeError::SidecarNotStarted { tail, .. } => {
			assert!(!tail.iter().any(|l| l.contains('\u{1b}')));
			assert!(tail.iter().any(|l| l.contains("\\u{1b}")));
		}
		other => panic!("expected SidecarNotStarted, got {other:?}"),
	}
}

#[tokio::test]
async fn a_sidecar_gone_after_its_start_is_reported_as_gone_not_as_a_bare_404() {
	let (_fake, engine) = engine_with(|_, _| not_found());
	let err = engine
		.settle_sidecar_within(NAME, &sidecar(), Origin::StartedNow, SIDECAR_READY_BOUND)
		.await
		.unwrap_err();
	match err {
		ComposeError::SidecarNotStarted { ref reason, .. } => {
			assert_eq!(reason, "it no longer exists");
		}
		other => panic!("expected SidecarNotStarted, got {other:?}"),
	}
	assert!(!err.to_string().contains("HTTP 404"));
}

fn delayed(by: Duration, reply: FakeReply) -> FakeReply {
	FakeReply::Delayed(by, Box::new(reply))
}

#[tokio::test]
async fn a_stalled_log_then_an_exit_fails_and_a_stale_running_sample_is_never_accepted() {
	let begun = Instant::now();
	let logs = Arc::new(AtomicUsize::new(0));
	let (_fake, engine) = engine_with(move |_, target| {
		if is_inspect(target) {
			if begun.elapsed() < Duration::from_millis(550) {
				running(0)
			} else {
				exited(1)
			}
		} else if logs.fetch_add(1, Ordering::SeqCst) == 0 {
			log(&["starting"])
		} else {
			delayed(Duration::from_secs(4), log(&["late"]))
		}
	});
	let err = engine
		.settle_sidecar_within(NAME, &sidecar(), Origin::StartedNow, SIDECAR_READY_BOUND)
		.await
		.unwrap_err();
	// The exit is seen at about 0.6 s; the reason is then read with the
	// bound still open, so the delayed tail may take about 4 s. The read
	// stays within the bound plus the one-second floor.
	assert!(begun.elapsed() < SIDECAR_READY_BOUND + Duration::from_secs(1));
	assert!(matches!(
		err,
		ComposeError::SidecarNotStarted { ref reason, .. } if reason.contains("exit code 1")
	));
}

#[tokio::test]
async fn a_log_that_always_stalls_gives_ready_by_the_inspects_after_the_window() {
	let (_fake, engine) = engine_with(|_, target| {
		if is_inspect(target) {
			running(0)
		} else {
			delayed(Duration::from_secs(4), log(&["starting"]))
		}
	});
	let started = Instant::now();
	engine
		.settle_sidecar_within(NAME, &sidecar(), Origin::StartedNow, SIDECAR_READY_BOUND)
		.await
		.unwrap();
	assert!(started.elapsed() >= STABILITY_WINDOW);
	assert!(started.elapsed() < Duration::from_secs(5));
}

#[tokio::test]
async fn a_log_read_that_outlasts_the_deadline_never_turns_a_running_sidecar_into_a_success() {
	let (_fake, engine) = engine_with(|_, target| {
		if is_inspect(target) {
			running(0)
		} else {
			delayed(Duration::from_secs(5), log(&["starting"]))
		}
	});
	let bound = Duration::from_secs(2);
	let started = Instant::now();
	let err = engine
		.settle_sidecar_within(NAME, &sidecar(), Origin::StartedNow, bound)
		.await
		.unwrap_err();
	assert!(started.elapsed() < bound + Duration::from_millis(500));
	assert!(matches!(err, ComposeError::SidecarNotReady { .. }));
}

#[tokio::test]
async fn a_running_answer_that_arrives_after_the_deadline_is_not_a_success() {
	let bound = Duration::from_secs(1);
	let (_fake, engine) = engine_with(move |_, target| {
		if is_inspect(target) {
			delayed(Duration::from_millis(1500), running(0))
		} else {
			not_found()
		}
	});
	let started = Instant::now();
	let err = engine
		.settle_sidecar_within(NAME, &sidecar(), Origin::StartedNow, bound)
		.await
		.unwrap_err();
	assert!(started.elapsed() < bound + Duration::from_millis(500));
	assert!(matches!(err, ComposeError::SidecarNotReady { .. }));
}

#[tokio::test]
async fn a_failure_seen_just_before_the_deadline_with_a_stalled_tail_keeps_the_failure() {
	let begun = Instant::now();
	let bound = Duration::from_secs(1);
	let (_fake, engine) = engine_with(move |_, target| {
		if is_inspect(target) {
			if begun.elapsed() < Duration::from_millis(550) {
				running(0)
			} else {
				exited(1)
			}
		} else {
			delayed(Duration::from_secs(5), log(&["boom"]))
		}
	});
	let err = engine
		.settle_sidecar_within(NAME, &sidecar(), Origin::StartedNow, bound)
		.await
		.unwrap_err();
	assert!(begun.elapsed() < bound + Duration::from_secs(1) + Duration::from_millis(500));
	match err {
		ComposeError::SidecarNotStarted { reason, tail, .. } => {
			assert!(reason.contains("exit code 1"), "{reason}");
			assert!(tail.is_empty(), "{tail:?}");
		}
		other => panic!("expected SidecarNotStarted, got {other:?}"),
	}
}

#[path = "sidecar_late_log_tests.rs"]
mod late_log;

#[tokio::test]
async fn the_tail_of_a_failed_sidecar_keeps_its_last_five_lines() {
	let (_fake, engine) = engine_with(|_, target| {
		if is_inspect(target) {
			exited(1)
		} else {
			log(&["l1", "l2", "l3", "l4", "l5", "l6", "l7"])
		}
	});
	let err = engine
		.settle_sidecar_within(NAME, &sidecar(), Origin::StartedNow, SHORT)
		.await
		.unwrap_err();
	match err {
		ComposeError::SidecarNotStarted { tail, .. } => {
			assert_eq!(tail, ["l3", "l4", "l5", "l6", "l7"].map(str::to_string));
		}
		other => panic!("expected SidecarNotStarted, got {other:?}"),
	}
}
