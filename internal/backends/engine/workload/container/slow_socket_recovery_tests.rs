//! Tests for the branches of a create recovery that the adoption cases do not
//! reach: a resend the daemon refuses, an image lookup that fails, the other
//! not-started states, and a create answered at once. Each case counts the
//! requests it sends, as the adoption cases do.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

use super::slow_socket_create_tests::{
	adoption_case, create_spec, creates, image_json, image_lookups, is_image_inspect, IMAGE,
};
use super::slow_socket_tests::{
	engine, freeze_once, listing, listings, CONTAINER, HASH, IMAGE_ID, REQUEST,
};
use crate::engine::fake_podman::{self, FakeReply};

#[tokio::test]
async fn resend_answered_409_with_nothing_listed_returns_the_409() {
	let frozen = Arc::new(AtomicBool::new(false));
	let sends = Arc::new(AtomicUsize::new(0));
	let fake = fake_podman::start_replying(move |method, target| {
		if method == "POST" && target.ends_with("/containers/create") {
			if sends.fetch_add(1, Ordering::SeqCst) == 0 {
				freeze_once(&frozen);
				return FakeReply::Silent;
			}
			return FakeReply::Body(409, r#"{"message":"already exists"}"#.into());
		}
		if method == "GET" && target.contains("/containers/json") {
			return FakeReply::Body(200, "[]".into());
		}
		FakeReply::Body(500, "unexpected request".into())
	});
	let err = engine(&fake)
		.create_with_request(CONTAINER, &create_spec(), Some(REQUEST), Some(HASH), IMAGE)
		.await
		.expect_err("a 409 with nothing listed is returned");
	assert!(err.is_status(409));
	assert_eq!(creates(&fake), 2);
	assert_eq!(
		listings(&fake),
		2,
		"listed before the resend and after the 409"
	);
}

#[tokio::test]
async fn image_lookup_answered_500_adopts_nothing() {
	let fake = adoption_case(listing("dddd", "created"), 500, "boom".into());
	let err = engine(&fake)
		.create_with_request(CONTAINER, &create_spec(), Some(REQUEST), Some(HASH), IMAGE)
		.await
		.expect_err("a failed image lookup adopts nothing");
	assert!(err.is_timeout());
	assert_eq!(image_lookups(&fake), 1);
}

#[tokio::test]
async fn container_in_any_not_started_state_is_adopted() {
	// The clock is frozen once for the whole test: a second freeze would panic
	// inside the fake, so every fake shares this flag.
	let frozen = Arc::new(AtomicBool::new(false));
	for state in ["configured", "initialized"] {
		let listed = listing("aaaa", state);
		let frozen = frozen.clone();
		let fake = fake_podman::start_replying(move |method, target| {
			if method == "POST" && target.ends_with("/containers/create") {
				freeze_once(&frozen);
				return FakeReply::Silent;
			}
			if method == "GET" && target.contains("/containers/json") {
				return FakeReply::Body(200, listed.clone());
			}
			if is_image_inspect(method, target) {
				return FakeReply::Body(200, image_json(IMAGE_ID));
			}
			FakeReply::Body(500, "unexpected request".into())
		});
		let created = engine(&fake)
			.create_with_request(CONTAINER, &create_spec(), Some(REQUEST), Some(HASH), IMAGE)
			.await
			.unwrap_or_else(|e| panic!("a {state} container is adopted: {e}"));
		assert_eq!(created["Id"].as_str(), Some("aaaa"));
	}
}

#[tokio::test]
async fn create_answered_at_once_is_sent_once() {
	let fake = fake_podman::start_replying(|_, _| FakeReply::Body(201, r#"{"Id":"bbbb"}"#.into()));
	let created = engine(&fake)
		.create_surviving_timeout(CONTAINER, &create_spec(), Some(HASH), IMAGE)
		.await
		.unwrap_or_else(|e| panic!("a create answered at once succeeds: {e}"));
	assert_eq!(created["Id"].as_str(), Some("bbbb"));
	assert_eq!(creates(&fake), 1);
	assert_eq!(listings(&fake), 0);
}
