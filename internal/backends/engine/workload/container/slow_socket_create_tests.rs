//! Tests for a create that the Podman socket did not answer in time: what is taken as
//! the created container, and what is not. Each case runs against the fake daemon and
//! counts the requests it sends, so an adoption of the wrong container fails the case.
//! The start cases live in `slow_socket_tests.rs`.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

use super::slow_socket_tests::{
	engine, freeze_once, listing, listing_with, listing_with_image, listings, sent, CONTAINER,
	HASH, IMAGE_ID, REQUEST,
};
use crate::engine::fake_podman::{self, FakePodman, FakeReply};

/// The image the create asks for.
pub(super) const IMAGE: &str = "proj-web:latest";

/// The body of the image inspect `image_id` makes, for an image with this id.
pub(super) fn image_json(id: &str) -> String {
	format!(r#"{{"Id":"{id}"}}"#)
}

/// Whether a request is the image inspect that `image_id` makes.
pub(super) fn is_image_inspect(method: &str, target: &str) -> bool {
	method == "GET" && target.contains("/images/") && target.ends_with("/json")
}

pub(super) fn create_spec() -> serde_json::Value {
	serde_json::json!({ "name": CONTAINER })
}

/// A daemon that never answers the first create. The listing is always `[]`.
fn silent_create_always() -> FakePodman {
	let frozen = Arc::new(AtomicBool::new(false));
	fake_podman::start_replying(move |method, target| {
		if method == "POST" && target.ends_with("/containers/create") {
			freeze_once(&frozen);
			return FakeReply::Silent;
		}
		if method == "GET" && target.contains("/containers/json") {
			return FakeReply::Body(200, "[]".into());
		}
		FakeReply::Body(500, "unexpected request".into())
	})
}

pub(super) fn creates(fake: &FakePodman) -> usize {
	sent(fake, "POST ", "/containers/create")
}

pub(super) fn image_lookups(fake: &FakePodman) -> usize {
	sent(fake, "GET ", "/images/")
}

// ---- create ---------------------------------------------------------------

#[tokio::test]
async fn silent_create_that_landed_is_found_in_the_listing() {
	let frozen = Arc::new(AtomicBool::new(false));
	let fake = fake_podman::start_replying(move |method, target| {
		if method == "POST" && target.ends_with("/containers/create") {
			freeze_once(&frozen);
			return FakeReply::Silent;
		}
		if method == "GET" && target.contains("/containers/json") {
			return FakeReply::Body(200, listing("aaaa", "created"));
		}
		if is_image_inspect(method, target) {
			return FakeReply::Body(200, image_json(IMAGE_ID));
		}
		FakeReply::Body(500, "unexpected request".into())
	});
	let created = engine(&fake)
		.create_with_request(CONTAINER, &create_spec(), Some(REQUEST), Some(HASH), IMAGE)
		.await
		.unwrap_or_else(|e| panic!("a create that landed is accepted: {e}"));
	assert_eq!(created["Id"].as_str(), Some("aaaa"));
	assert_eq!(creates(&fake), 1);
}

#[tokio::test]
async fn listed_container_with_another_hash_is_not_adopted() {
	let frozen = Arc::new(AtomicBool::new(false));
	let fake = fake_podman::start_replying(move |method, target| {
		if method == "POST" && target.ends_with("/containers/create") {
			freeze_once(&frozen);
			return FakeReply::Silent;
		}
		if method == "GET" && target.contains("/containers/json") {
			return FakeReply::Body(200, listing_with("aaaa", "created", "other-hash"));
		}
		FakeReply::Body(500, "unexpected request".into())
	});
	let err = engine(&fake)
		.create_with_request(CONTAINER, &create_spec(), Some(REQUEST), Some(HASH), IMAGE)
		.await
		.expect_err("a container from an earlier run is not adopted");
	assert!(err.is_timeout(), "the timeout is the error in hand");
	assert_eq!(creates(&fake), 1, "no further create is sent");
}

#[tokio::test]
async fn listed_container_that_already_started_is_not_adopted() {
	let fake = adoption_case(listing("aaaa", "exited"), 200, image_json(IMAGE_ID));
	let err = engine(&fake)
		.create_with_request(CONTAINER, &create_spec(), Some(REQUEST), Some(HASH), IMAGE)
		.await
		.expect_err("a started container is not adopted");
	assert!(err.is_timeout());
	assert_eq!(creates(&fake), 1);
	assert_eq!(image_lookups(&fake), 0, "the image is not looked up");
}

#[tokio::test]
async fn without_an_expected_hash_no_container_is_adopted() {
	let fake = adoption_case(listing("aaaa", "created"), 200, image_json(IMAGE_ID));
	let err = engine(&fake)
		.create_with_request(CONTAINER, &create_spec(), Some(REQUEST), None, IMAGE)
		.await
		.expect_err("with no hash to compare, a created container is not adopted");
	assert!(err.is_timeout());
	assert_eq!(creates(&fake), 1);
	assert_eq!(image_lookups(&fake), 0, "the image is not looked up");
}

#[tokio::test]
async fn silent_create_not_landed_is_sent_again_and_answers() {
	let frozen = Arc::new(AtomicBool::new(false));
	let sends = Arc::new(AtomicUsize::new(0));
	let fake = fake_podman::start_replying(move |method, target| {
		if method == "POST" && target.ends_with("/containers/create") {
			if sends.fetch_add(1, Ordering::SeqCst) == 0 {
				freeze_once(&frozen);
				return FakeReply::Silent;
			}
			return FakeReply::Body(201, r#"{"Id":"bbbb"}"#.into());
		}
		if method == "GET" && target.contains("/containers/json") {
			return FakeReply::Body(200, "[]".into());
		}
		FakeReply::Body(500, "unexpected request".into())
	});
	let created = engine(&fake)
		.create_with_request(CONTAINER, &create_spec(), Some(REQUEST), Some(HASH), IMAGE)
		.await
		.unwrap_or_else(|e| panic!("the second create answers: {e}"));
	assert_eq!(created["Id"].as_str(), Some("bbbb"));
	assert_eq!(creates(&fake), 2);
}

#[tokio::test]
async fn create_answered_409_after_a_silent_first_try_uses_the_listing() {
	let frozen = Arc::new(AtomicBool::new(false));
	let sends = Arc::new(AtomicUsize::new(0));
	let lists = Arc::new(AtomicUsize::new(0));
	let fake = fake_podman::start_replying(move |method, target| {
		if method == "POST" && target.ends_with("/containers/create") {
			if sends.fetch_add(1, Ordering::SeqCst) == 0 {
				freeze_once(&frozen);
				return FakeReply::Silent;
			}
			return FakeReply::Body(409, r#"{"message":"already exists"}"#.into());
		}
		if method == "GET" && target.contains("/containers/json") {
			// Empty before the retry, present once the 409 says it exists.
			if lists.fetch_add(1, Ordering::SeqCst) == 0 {
				return FakeReply::Body(200, "[]".into());
			}
			return FakeReply::Body(200, listing("cccc", "created"));
		}
		if is_image_inspect(method, target) {
			return FakeReply::Body(200, image_json(IMAGE_ID));
		}
		FakeReply::Body(500, "unexpected request".into())
	});
	let created = engine(&fake)
		.create_with_request(CONTAINER, &create_spec(), Some(REQUEST), Some(HASH), IMAGE)
		.await
		.unwrap_or_else(|e| {
			panic!("a 409 with the container listed is the create that landed: {e}")
		});
	assert_eq!(created["Id"].as_str(), Some("cccc"));
	assert_eq!(creates(&fake), 2);
}

#[tokio::test]
async fn already_exists_500_adopts_a_matching_container() {
	let frozen = Arc::new(AtomicBool::new(false));
	let sends = Arc::new(AtomicUsize::new(0));
	let lists = Arc::new(AtomicUsize::new(0));
	let fake = fake_podman::start_replying(move |method, target| {
		if method == "POST" && target.ends_with("/containers/create") {
			if sends.fetch_add(1, Ordering::SeqCst) == 0 {
				freeze_once(&frozen);
				return FakeReply::Silent;
			}
			return FakeReply::Body(500, "container already exists".into());
		}
		if method == "GET" && target.contains("/containers/json") {
			if lists.fetch_add(1, Ordering::SeqCst) == 0 {
				return FakeReply::Body(200, "[]".into());
			}
			return FakeReply::Body(200, listing("eeee", "created"));
		}
		if is_image_inspect(method, target) {
			return FakeReply::Body(200, image_json(IMAGE_ID));
		}
		FakeReply::Body(500, "unexpected request".into())
	});
	let created = engine(&fake)
		.create_with_request(CONTAINER, &create_spec(), Some(REQUEST), Some(HASH), IMAGE)
		.await
		.unwrap_or_else(|e| panic!("a matching container is adopted: {e}"));
	assert_eq!(created["Id"].as_str(), Some("eeee"));
	assert_eq!(creates(&fake), 2);
}

#[tokio::test]
async fn already_exists_500_does_not_adopt_another_hash() {
	let frozen = Arc::new(AtomicBool::new(false));
	let sends = Arc::new(AtomicUsize::new(0));
	let lists = Arc::new(AtomicUsize::new(0));
	let fake = fake_podman::start_replying(move |method, target| {
		if method == "POST" && target.ends_with("/containers/create") {
			if sends.fetch_add(1, Ordering::SeqCst) == 0 {
				freeze_once(&frozen);
				return FakeReply::Silent;
			}
			return FakeReply::Body(500, "container already exists".into());
		}
		if method == "GET" && target.contains("/containers/json") {
			if lists.fetch_add(1, Ordering::SeqCst) == 0 {
				return FakeReply::Body(200, "[]".into());
			}
			return FakeReply::Body(200, listing_with("ffff", "created", "other-hash"));
		}
		FakeReply::Body(500, "unexpected request".into())
	});
	let err = engine(&fake)
		.create_with_request(CONTAINER, &create_spec(), Some(REQUEST), Some(HASH), IMAGE)
		.await
		.expect_err("a container with another hash is not adopted");
	assert!(err.is_status(500), "the already-exists error is the answer");
	assert_eq!(creates(&fake), 2);
}

#[tokio::test]
async fn silent_create_every_time_gives_up_after_three_sends() {
	let fake = silent_create_always();
	let err = engine(&fake)
		.create_with_request(CONTAINER, &create_spec(), Some(REQUEST), Some(HASH), IMAGE)
		.await
		.expect_err("three silent creates fail");
	assert!(err.is_timeout());
	assert_eq!(creates(&fake), 3);
}

#[tokio::test]
async fn silent_create_with_a_failing_listing_reports_the_timeout() {
	let frozen = Arc::new(AtomicBool::new(false));
	let fake = fake_podman::start_replying(move |method, target| {
		if method == "POST" && target.ends_with("/containers/create") {
			freeze_once(&frozen);
			return FakeReply::Silent;
		}
		if method == "GET" && target.contains("/containers/json") {
			return FakeReply::Body(500, "listing broke".into());
		}
		FakeReply::Body(500, "unexpected request".into())
	});
	let err = engine(&fake)
		.create_with_request(CONTAINER, &create_spec(), Some(REQUEST), Some(HASH), IMAGE)
		.await
		.expect_err("an unreadable state fails");
	assert!(err.is_timeout());
	assert_eq!(creates(&fake), 1);
}

#[tokio::test]
async fn create_refused_with_500_fails_at_once() {
	let fake = fake_podman::start_replying(|_, _| FakeReply::Body(500, "boom".into()));
	let err = engine(&fake)
		.create_with_request(CONTAINER, &create_spec(), Some(REQUEST), Some(HASH), IMAGE)
		.await
		.expect_err("a refused create fails");
	assert!(err.is_status(500));
	assert_eq!(creates(&fake), 1);
	assert_eq!(listings(&fake), 0);
}

/// A create that timed out, then a listing with `listed` under the name. The
/// image inspect answers with `image_status` and `image_body`.
pub(super) fn adoption_case(listed: String, image_status: u16, image_body: String) -> FakePodman {
	let frozen = Arc::new(AtomicBool::new(false));
	fake_podman::start_replying(move |method, target| {
		if method == "POST" && target.ends_with("/containers/create") {
			freeze_once(&frozen);
			return FakeReply::Silent;
		}
		if method == "GET" && target.contains("/containers/json") {
			return FakeReply::Body(200, listed.clone());
		}
		if is_image_inspect(method, target) {
			return FakeReply::Body(image_status, image_body.clone());
		}
		FakeReply::Body(500, "unexpected request".into())
	})
}

#[tokio::test]
async fn listed_container_with_another_image_is_not_adopted() {
	let fake = adoption_case(
		listing_with_image("dddd", "created", HASH, "sha256:older"),
		200,
		image_json(IMAGE_ID),
	);
	let err = engine(&fake)
		.create_with_request(CONTAINER, &create_spec(), Some(REQUEST), Some(HASH), IMAGE)
		.await
		.expect_err("a container of an older image is not adopted");
	assert!(err.is_timeout(), "the timeout is the error in hand");
	assert_eq!(image_lookups(&fake), 1, "the image is compared");
	assert_eq!(creates(&fake), 1, "no further create is sent");
}

#[tokio::test]
async fn listed_container_is_not_adopted_when_the_image_cannot_be_resolved() {
	let fake = adoption_case(
		listing("dddd", "created"),
		404,
		r#"{"message":"no such image"}"#.into(),
	);
	let err = engine(&fake)
		.create_with_request(CONTAINER, &create_spec(), Some(REQUEST), Some(HASH), IMAGE)
		.await
		.expect_err("a container is not adopted when its image cannot be resolved");
	assert!(err.is_timeout(), "the timeout is the error in hand");
	assert_eq!(image_lookups(&fake), 1);
}

#[tokio::test]
async fn listed_container_without_an_image_id_is_not_adopted() {
	let fake = adoption_case(
		listing_with_image("dddd", "created", HASH, ""),
		200,
		image_json(IMAGE_ID),
	);
	let err = engine(&fake)
		.create_with_request(CONTAINER, &create_spec(), Some(REQUEST), Some(HASH), IMAGE)
		.await
		.expect_err("a container that records no image is not adopted");
	assert!(err.is_timeout());
	assert_eq!(image_lookups(&fake), 0, "the image is not looked up");
}

#[tokio::test]
async fn the_image_is_not_looked_up_for_a_container_with_another_hash() {
	let fake = adoption_case(
		listing_with("dddd", "created", "other-hash"),
		200,
		image_json(IMAGE_ID),
	);
	let err = engine(&fake)
		.create_with_request(CONTAINER, &create_spec(), Some(REQUEST), Some(HASH), IMAGE)
		.await
		.expect_err("a container with another hash is not adopted");
	assert!(err.is_timeout());
	assert_eq!(image_lookups(&fake), 0, "the image is not looked up");
}

/// The JSON bodies of the create requests the fake answered, in order.
fn create_bodies(fake: &FakePodman) -> Vec<serde_json::Value> {
	let requests = fake
		.requests
		.lock()
		.expect("the request log is not poisoned");
	let bodies = fake.bodies.lock().expect("the body log is not poisoned");
	requests
		.iter()
		.enumerate()
		.filter(|(_, r)| r.starts_with("POST ") && r.contains("/containers/create"))
		.map(|(i, _)| serde_json::from_slice(&bodies[i]).expect("the create payload is JSON"))
		.collect()
}

#[tokio::test]
async fn matching_container_from_another_create_is_not_adopted() {
	let listed = format!(
		r#"[{{"Id":"dddd","Names":["/{CONTAINER}"],"State":"created","ImageID":"{IMAGE_ID}","Labels":{{"podup.config-hash":"{HASH}","podup.create-request":"ffffffffffffffff"}}}}]"#
	);
	let fake = adoption_case(listed, 200, image_json(IMAGE_ID));
	let err = engine(&fake)
		.create_with_request(CONTAINER, &create_spec(), Some(REQUEST), Some(HASH), IMAGE)
		.await
		.expect_err("a container of another create is not adopted");
	assert!(err.is_timeout());
	assert_eq!(image_lookups(&fake), 0, "the image is not looked up");
}

#[tokio::test]
async fn listed_container_without_a_request_label_is_not_adopted() {
	let listed = format!(
		r#"[{{"Id":"dddd","Names":["/{CONTAINER}"],"State":"created","ImageID":"{IMAGE_ID}","Labels":{{"podup.config-hash":"{HASH}"}}}}]"#
	);
	let fake = adoption_case(listed, 200, image_json(IMAGE_ID));
	let err = engine(&fake)
		.create_with_request(CONTAINER, &create_spec(), Some(REQUEST), Some(HASH), IMAGE)
		.await
		.expect_err("a container without the request label is not adopted");
	assert!(err.is_timeout());
	assert_eq!(image_lookups(&fake), 0, "the image is not looked up");
}

#[tokio::test]
async fn create_retries_reuse_the_same_request_label() {
	let fake = silent_create_always();
	let err = engine(&fake)
		.create_surviving_timeout(CONTAINER, &create_spec(), Some(HASH), IMAGE)
		.await
		.expect_err("three silent creates fail");
	assert!(err.is_timeout());
	assert_eq!(creates(&fake), 3);
	let bodies = create_bodies(&fake);
	assert_eq!(bodies.len(), 3, "three create bodies are read");
	let labels: Vec<&str> = bodies
		.iter()
		.map(|b| {
			b["labels"]["podup.create-request"]
				.as_str()
				.expect("each create carries the request label as a string")
		})
		.collect();
	for label in &labels {
		assert_eq!(label.len(), 16, "the label is 16 characters");
		assert!(
			label.chars().all(|c| c.is_ascii_hexdigit()),
			"{label} is hex"
		);
	}
	assert!(
		labels.iter().all(|l| *l == labels[0]),
		"the sends share one label"
	);
	let spec_labels = create_spec()["labels"]
		.as_object()
		.cloned()
		.unwrap_or_default();
	for (key, value) in &spec_labels {
		assert_eq!(&bodies[0]["labels"][key], value, "{key} is kept");
	}
	let sent_labels = bodies[0]["labels"]
		.as_object()
		.expect("labels is an object");
	assert_eq!(sent_labels.len(), spec_labels.len() + 1);
}

#[tokio::test]
async fn two_creates_carry_different_request_labels() {
	let first = fake_podman::start_replying(|_, _| FakeReply::Body(201, r#"{"Id":"bbbb"}"#.into()));
	let second =
		fake_podman::start_replying(|_, _| FakeReply::Body(201, r#"{"Id":"bbbb"}"#.into()));
	engine(&first)
		.create_surviving_timeout(CONTAINER, &create_spec(), Some(HASH), IMAGE)
		.await
		.expect("the create answers");
	engine(&second)
		.create_surviving_timeout(CONTAINER, &create_spec(), Some(HASH), IMAGE)
		.await
		.expect("the create answers");
	let a = create_bodies(&first)[0]["labels"]["podup.create-request"].clone();
	let b = create_bodies(&second)[0]["labels"]["podup.create-request"].clone();
	assert_ne!(a, b, "each call has its own request label");
}

#[tokio::test]
async fn a_spec_whose_labels_are_not_an_object_is_sent_as_it_is_and_adopts_nothing() {
	let frozen = Arc::new(AtomicBool::new(false));
	let fake = fake_podman::start_replying(move |method, target| {
		if method == "POST" && target.ends_with("/containers/create") {
			freeze_once(&frozen);
			return FakeReply::Silent;
		}
		if method == "GET" && target.contains("/containers/json") {
			return FakeReply::Body(200, listing("aaaa", "created"));
		}
		if is_image_inspect(method, target) {
			return FakeReply::Body(200, image_json(IMAGE_ID));
		}
		FakeReply::Body(500, "unexpected request".into())
	});
	let spec = serde_json::json!({ "name": CONTAINER, "labels": "x" });
	let err = engine(&fake)
		.create_surviving_timeout(CONTAINER, &spec, Some(HASH), IMAGE)
		.await
		.expect_err("a spec that cannot carry the label adopts nothing");
	assert!(err.is_timeout());
	assert_eq!(creates(&fake), 1);
	assert_eq!(create_bodies(&fake)[0], spec, "the spec is sent unchanged");
}

#[tokio::test]
async fn container_found_at_the_last_look_is_adopted() {
	let frozen = Arc::new(AtomicBool::new(false));
	let looks = Arc::new(AtomicUsize::new(0));
	let fake = fake_podman::start_replying(move |method, target| {
		if method == "POST" && target.ends_with("/containers/create") {
			freeze_once(&frozen);
			return FakeReply::Silent;
		}
		if method == "GET" && target.contains("/containers/json") {
			// Empty before the second and the third send; present at the last look.
			if looks.fetch_add(1, Ordering::SeqCst) < 2 {
				return FakeReply::Body(200, "[]".into());
			}
			return FakeReply::Body(200, listing("aaaa", "created"));
		}
		if is_image_inspect(method, target) {
			return FakeReply::Body(200, image_json(IMAGE_ID));
		}
		FakeReply::Body(500, "unexpected request".into())
	});
	let created = engine(&fake)
		.create_with_request(CONTAINER, &create_spec(), Some(REQUEST), Some(HASH), IMAGE)
		.await
		.unwrap_or_else(|e| panic!("the container at the last look is adopted: {e}"));
	assert_eq!(created["Id"].as_str(), Some("aaaa"));
	assert_eq!(creates(&fake), 3);
	assert_eq!(listings(&fake), 3);
}
