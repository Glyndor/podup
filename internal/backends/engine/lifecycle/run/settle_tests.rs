//! The settling of a run after its output stream breaks, against the fake server:
//! a container that stops within the limit is an end, one that still runs at the
//! limit is a cut.
#![cfg(unix)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::engine::fake_podman::{self, FakePodman, FakeReply};
use crate::engine::{Engine, RunOverrides};

/// What one question to the container listing answers.
#[derive(Clone, Copy)]
enum Answer {
	/// The container is in this state.
	State(&'static str),
	/// The daemon fails the question.
	Fails,
}

/// A fake whose listing answers `answer(n)` to the `n`-th question, counting from
/// 1. The counter is the number of questions asked so far.
fn fake_answers(
	answer: impl Fn(usize) -> Answer + Send + Sync + 'static,
) -> (FakePodman, Arc<AtomicUsize>) {
	let asked = Arc::new(AtomicUsize::new(0));
	let counter = asked.clone();
	let fake = fake_podman::start_replying(move |method, target| {
		if method == "GET" && target.contains("/containers/json") {
			let n = counter.fetch_add(1, Ordering::SeqCst) + 1;
			match answer(n) {
				Answer::State(state) => FakeReply::Body(
					200,
					format!(
						r#"[{{"Id":"cafe","Names":["/proj-app-run-1"],"Image":"img","State":"{state}"}}]"#
					),
				),
				Answer::Fails => FakeReply::Body(500, r#"{"message":"boom"}"#.to_string()),
			}
		} else {
			FakeReply::Body(404, String::new())
		}
	});
	(fake, asked)
}

/// A fake whose listing answers "running" until the `stop_at`-th question, which
/// answers "exited". With `None` the container never stops.
fn fake_listing(stop_at: Option<usize>) -> (FakePodman, Arc<AtomicUsize>) {
	fake_answers(move |n| match stop_at {
		Some(s) if n >= s => Answer::State("exited"),
		_ => Answer::State("running"),
	})
}

fn engine(fake: &FakePodman) -> Engine {
	Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir()).with_run_overrides(
		RunOverrides {
			interactive: true,
			..Default::default()
		},
	)
}

#[tokio::test]
async fn a_container_that_stops_at_the_third_question_is_settled_as_stopped() {
	let (fake, asked) = fake_listing(Some(3));
	let engine = engine(&fake);
	let answer = engine.still_running_after_break("proj-app-run-1").await;
	assert_eq!(answer, Some(false));
	assert_eq!(
		asked.load(Ordering::SeqCst),
		3,
		"the state was not asked three times"
	);
}

#[tokio::test]
async fn a_failed_question_before_a_stop_does_not_settle_the_run_as_running() {
	let (fake, asked) = fake_answers(|n| {
		if n == 1 {
			Answer::Fails
		} else {
			Answer::State("exited")
		}
	});
	let engine = engine(&fake);
	let started = Instant::now();
	let answer = engine.still_running_after_break("proj-app-run-1").await;
	let took = started.elapsed();
	assert_eq!(answer, Some(false));
	assert!(
		took < Duration::from_secs(1),
		"a failed question waited {took:?} instead of asking again"
	);
	assert_eq!(asked.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn a_listing_that_always_fails_is_unknown_after_the_limit() {
	let (fake, _) = fake_answers(|_| Answer::Fails);
	let engine = engine(&fake);
	let started = Instant::now();
	let answer = engine.still_running_after_break("proj-app-run-1").await;
	let took = started.elapsed();
	assert_eq!(answer, None);
	assert!(
		took >= Duration::from_secs(3),
		"gave up after {took:?}, before the limit"
	);
	assert!(took < Duration::from_secs(5), "took {took:?} to settle");
}

#[tokio::test]
async fn a_container_that_never_stops_is_running_after_the_limit() {
	let (fake, asked) = fake_listing(None);
	let engine = engine(&fake);
	let started = Instant::now();
	let answer = engine.still_running_after_break("proj-app-run-1").await;
	let took = started.elapsed();
	assert_eq!(answer, Some(true));
	assert!(
		took >= Duration::from_secs(3),
		"gave up after {took:?}, before the limit"
	);
	assert!(took < Duration::from_secs(5), "took {took:?} to settle");
	assert!(
		asked.load(Ordering::SeqCst) > 3,
		"the state was asked only once or twice"
	);
}
