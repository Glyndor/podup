//! Tests for a create or a start that the Podman socket answers too late.
//!
//! Each case runs against the fake daemon. The clock is frozen when the first
//! silent request arrives, so the client's 120 s deadline and my pauses are
//! reached without waiting for them. Each case counts the requests it sends, so
//! a start that is sent twice, or a create that adopts a container it should
//! not, shows up as a failure.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

use super::slow_socket::has_started;
use crate::engine::fake_podman::{self, FakePodman, FakeReply};
use crate::engine::Engine;

pub(super) const CONTAINER: &str = "proj-web-1";
/// The config hash every create in these tests sends.
pub(super) const HASH: &str = "hash-of-this-call";
/// The image the create asks for, and the id the daemon resolves it to now.
pub(super) const IMAGE_ID: &str = "sha256:current";
/// The request label of the call under test. A listed container carries it
/// only when this call's create made it.
pub(super) const REQUEST: &str = "0123456789abcdef";

/// One listing entry for the container, carrying the config hash of this call.
pub(super) fn listing(id: &str, state: &str) -> String {
	listing_with(id, state, HASH)
}

/// One listing entry for the container, carrying the given config hash and
/// the image id the daemon resolves the image to now.
pub(super) fn listing_with(id: &str, state: &str, hash: &str) -> String {
	listing_with_image(id, state, hash, IMAGE_ID)
}

/// One listing entry for the container, with the given config hash, the given
/// image id (empty for a container that records no image) and the request label
/// of `REQUEST`.
pub(super) fn listing_with_image(id: &str, state: &str, hash: &str, image_id: &str) -> String {
	format!(
		r#"[{{"Id":"{id}","Names":["/{CONTAINER}"],"State":"{state}","ImageID":"{image_id}","Labels":{{"podup.config-hash":"{hash}","podup.create-request":"{REQUEST}"}}}}]"#
	)
}

pub(super) fn engine(fake: &FakePodman) -> Engine {
	Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir())
}

/// Freezes the clock the first time it is called. A second call would panic
/// inside tokio, so the flag makes it idempotent.
pub(super) fn freeze_once(frozen: &AtomicBool) {
	if !frozen.swap(true, Ordering::SeqCst) {
		tokio::time::pause();
	}
}

/// Requests sent so far whose line starts with `method` and contains `needle`.
pub(super) fn sent(fake: &FakePodman, method: &str, needle: &str) -> usize {
	fake.requests
		.lock()
		.expect("the request log is not poisoned")
		.iter()
		.filter(|r| r.starts_with(method) && r.contains(needle))
		.count()
}

fn starts(fake: &FakePodman) -> usize {
	sent(fake, "POST ", "/start")
}

pub(super) fn listings(fake: &FakePodman) -> usize {
	sent(fake, "GET ", "/containers/json")
}

/// A daemon that never answers the start. Each listing answers the next look in
/// `looks` (`None` is an empty listing), and the last look repeats.
fn silent_start_with_looks(looks: &'static [Option<&'static str>]) -> FakePodman {
	let frozen = Arc::new(AtomicBool::new(false));
	let looked = Arc::new(AtomicUsize::new(0));
	fake_podman::start_replying(move |method, target| {
		if method == "POST" && target.ends_with("/start") {
			freeze_once(&frozen);
			return FakeReply::Silent;
		}
		if method == "GET" && target.contains("/containers/json") {
			let look = looked.fetch_add(1, Ordering::SeqCst).min(looks.len() - 1);
			return match looks[look] {
				Some(state) => FakeReply::Body(200, listing("aaaa", state)),
				None => FakeReply::Body(200, "[]".into()),
			};
		}
		FakeReply::Body(500, "unexpected request".into())
	})
}

// ---- start ----------------------------------------------------------------

#[tokio::test]
async fn start_answered_at_once_is_sent_once() {
	let fake = fake_podman::start_replying(|_, _| FakeReply::Body(204, String::new()));
	let result = engine(&fake).start_surviving_timeout(CONTAINER).await;
	assert!(result.is_ok(), "a start answered at once succeeds");
	assert_eq!(starts(&fake), 1);
	assert_eq!(
		listings(&fake),
		0,
		"the listing is not asked when there is no timeout"
	);
}

#[tokio::test]
async fn silent_start_that_landed_as_running_is_not_sent_again() {
	let fake = silent_start_with_looks(&[Some("running")]);
	let result = engine(&fake).start_surviving_timeout(CONTAINER).await;
	assert!(
		result.is_ok(),
		"a container that is running means the start landed"
	);
	assert_eq!(starts(&fake), 1);
	assert_eq!(listings(&fake), 1);
}

#[tokio::test]
async fn silent_start_that_already_exited_is_not_sent_again() {
	let fake = silent_start_with_looks(&[Some("exited")]);
	let result = engine(&fake).start_surviving_timeout(CONTAINER).await;
	assert!(
		result.is_ok(),
		"a job that already ran must not be started a second time"
	);
	assert_eq!(starts(&fake), 1);
	assert_eq!(listings(&fake), 1);
}

#[tokio::test]
async fn start_that_lands_during_the_watch_is_not_sent_again() {
	let fake = silent_start_with_looks(&[Some("created"), Some("running")]);
	let result = engine(&fake).start_surviving_timeout(CONTAINER).await;
	assert!(
		result.is_ok(),
		"a start that landed while I watched succeeds"
	);
	assert_eq!(starts(&fake), 1, "the start is not sent again");
	assert_eq!(listings(&fake), 2);
}

#[tokio::test]
async fn job_that_ran_and_exited_during_the_watch_is_not_started_again() {
	let fake = silent_start_with_looks(&[Some("created"), Some("exited")]);
	let result = engine(&fake).start_surviving_timeout(CONTAINER).await;
	assert!(
		result.is_ok(),
		"a job that ran while I watched must not be started a second time"
	);
	assert_eq!(starts(&fake), 1);
	assert_eq!(listings(&fake), 2);
}

#[tokio::test]
async fn silent_start_never_started_is_not_sent_again() {
	let fake = silent_start_with_looks(&[Some("created"), Some("created")]);
	let err = engine(&fake)
		.start_surviving_timeout(CONTAINER)
		.await
		.expect_err("a start that never landed fails");
	assert!(err.is_timeout(), "the error is the timeout itself");
	assert_eq!(starts(&fake), 1, "a second start is never sent");
	assert_eq!(listings(&fake), 2);
}

#[tokio::test]
async fn unreadable_state_is_not_a_start_that_landed() {
	let fake = silent_start_with_looks(&[Some(""), Some("")]);
	let err = engine(&fake)
		.start_surviving_timeout(CONTAINER)
		.await
		.expect_err("an empty state proves nothing");
	assert!(err.is_timeout());
	assert_eq!(starts(&fake), 1);
}

#[tokio::test]
async fn unknown_state_is_not_a_start_that_landed() {
	let fake = silent_start_with_looks(&[Some("unknown"), Some("unknown")]);
	let err = engine(&fake)
		.start_surviving_timeout(CONTAINER)
		.await
		.expect_err("an unknown state proves nothing");
	assert!(err.is_timeout());
	assert_eq!(starts(&fake), 1);
}

#[tokio::test]
async fn silent_start_with_an_empty_listing_is_not_retried() {
	let fake = silent_start_with_looks(&[None]);
	let err = engine(&fake)
		.start_surviving_timeout(CONTAINER)
		.await
		.expect_err("a missing container fails");
	assert!(err.is_timeout());
	assert_eq!(starts(&fake), 1);
	assert_eq!(listings(&fake), 1);
}

#[tokio::test]
async fn silent_start_with_a_failing_listing_reports_the_timeout() {
	let frozen = Arc::new(AtomicBool::new(false));
	let fake = fake_podman::start_replying(move |method, target| {
		if method == "POST" && target.ends_with("/start") {
			freeze_once(&frozen);
			return FakeReply::Silent;
		}
		if method == "GET" && target.contains("/containers/json") {
			return FakeReply::Body(500, "listing broke".into());
		}
		FakeReply::Body(500, "unexpected request".into())
	});
	let err = engine(&fake)
		.start_surviving_timeout(CONTAINER)
		.await
		.expect_err("an unreadable state fails");
	assert!(
		err.is_timeout(),
		"the timeout is the error, not the listing's 500"
	);
	assert_eq!(starts(&fake), 1);
	assert_eq!(listings(&fake), 1);
}

#[tokio::test]
async fn start_refused_with_500_fails_at_once() {
	let fake = fake_podman::start_replying(|_, _| FakeReply::Body(500, "boom".into()));
	let err = engine(&fake)
		.start_surviving_timeout(CONTAINER)
		.await
		.expect_err("a refused start fails");
	assert!(err.is_status(500));
	assert_eq!(starts(&fake), 1);
	assert_eq!(listings(&fake), 0);
}

#[test]
fn has_started_is_true_only_for_states_that_say_the_container_ran() {
	for state in [
		"running",
		"Running",
		"paused",
		"exited",
		"stopped",
		"stopping",
		"removing",
		"restarting",
	] {
		assert!(has_started(state), "{state} says the container ran");
	}
	for state in ["created", "configured", "initialized", "", "unknown"] {
		assert!(
			!has_started(state),
			"{state:?} does not say the container ran"
		);
	}
}
