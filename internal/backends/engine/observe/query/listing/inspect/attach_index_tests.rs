//! What `attach` follows when it is asked for a replica by its number and when it
//! is not: a replica out of range, a one-off run that is not a replica, a service
//! whose container has its own name, and a service with no replica that answers.

use crate::compose::parse_str;
use crate::engine::fake_podman::{self, FakeReply};
use crate::engine::Engine;
use crate::error::ComposeError;

/// The listing of two replicas of `web`, both running.
const TWO_REPLICAS: &str = r#"[{"Names":["/proj-web-1"],"State":"running","Labels":{"podup.service":"web","podup.config-hash":"h"}},{"Names":["/proj-web-2"],"State":"running","Labels":{"podup.service":"web","podup.config-hash":"h"}}]"#;

#[tokio::test]
#[cfg(unix)]
async fn attach_without_an_index_says_so_when_no_replica_answers() {
	let fake = fake_podman::start_replying(move |method, target| {
		if method == "GET" && target.contains("/containers/json") {
			FakeReply::Body(200, TWO_REPLICAS.to_string())
		} else {
			FakeReply::Body(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let e = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let file = parse_str("services:\n  web:\n    image: x\n").unwrap();
	let err = e
		.attach_with_index(&file, "web", None)
		.await
		.expect_err("no replica answers, so there is nothing to attach to");
	assert!(
		matches!(&err, ComposeError::Unsupported(message) if message == "attach: no running container for service 'web'"),
		"{err}"
	);
}

#[tokio::test]
#[cfg(unix)]
async fn attach_to_an_index_past_the_replicas_there_are_is_refused_before_any_log_is_read() {
	let listing = r#"[{"Names":["/proj-web-1"],"State":"running","Labels":{"podup.service":"web","podup.config-hash":"h"}}]"#;
	let fake = fake_podman::start_replying(move |method, target| {
		if method == "GET" && target.contains("/containers/json") {
			FakeReply::Body(200, listing.to_string())
		} else if method == "GET" && target.contains("/proj-web-1/json") {
			FakeReply::Body(200, r#"{"State":{"Status":"running"}}"#.to_string())
		} else {
			FakeReply::Body(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let e = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let file = parse_str("services:\n  web:\n    image: x\n").unwrap();
	let err = e
		.attach_with_index(&file, "web", Some(2))
		.await
		.expect_err("the service has one replica, not two");
	assert!(
		matches!(&err, ComposeError::ReplicaIndex { index: 2, service } if service == "web"),
		"{err}"
	);
	let requests = fake.requests.lock().unwrap().clone();
	assert!(
		!requests.iter().any(|r| r.contains("/logs")),
		"{requests:?}"
	);
}

#[tokio::test]
#[cfg(unix)]
async fn attach_without_an_index_does_not_follow_a_one_off_run_of_the_service() {
	let listing = r#"[{"Names":["/proj-web-1"],"State":"running","Labels":{"podup.service":"web","podup.config-hash":"h"}},{"Names":["/proj-web-run-4242"],"State":"running","Labels":{"podup.service":"web","podup.oneoff":"true","podup.config-hash":"h"}}]"#;
	let fake = fake_podman::start_replying(move |method, target| {
		if method == "GET" && target.contains("/containers/json") {
			FakeReply::Body(200, listing.to_string())
		} else if method == "GET" && target.contains("/json") {
			FakeReply::Body(200, r#"{"State":{"Status":"running"}}"#.to_string())
		} else if method == "GET" && target.contains("/logs") {
			FakeReply::ChunkedEnd(vec![])
		} else {
			FakeReply::Body(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let e = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let file = parse_str("services:\n  web:\n    image: x\n").unwrap();
	e.attach_with_index(&file, "web", None)
		.await
		.expect("the replica runs and its stream ends cleanly");
	let requests = fake.requests.lock().unwrap().clone();
	assert!(
		requests
			.iter()
			.any(|r| r.contains("/containers/proj-web-1/logs")),
		"{requests:?}"
	);
	assert!(
		!requests.iter().any(|r| r.contains("proj-web-run-4242")),
		"{requests:?}"
	);
}

#[tokio::test]
#[cfg(unix)]
async fn attach_index_one_follows_a_container_that_has_its_own_name() {
	let listing = r#"[{"Names":["/custom-web"],"State":"running","Labels":{"podup.service":"web","podup.config-hash":"h"}}]"#;
	let fake = fake_podman::start_replying(move |method, target| {
		if method == "GET" && target.contains("/containers/json") {
			FakeReply::Body(200, listing.to_string())
		} else if method == "GET" && target.contains("/custom-web/json") {
			FakeReply::Body(200, r#"{"State":{"Status":"running"}}"#.to_string())
		} else if method == "GET" && target.contains("/custom-web/logs") {
			FakeReply::ChunkedEnd(vec![])
		} else {
			FakeReply::Body(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let e = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let file =
		parse_str("services:\n  web:\n    image: x\n    container_name: custom-web\n").unwrap();
	e.attach_with_index(&file, "web", Some(1))
		.await
		.expect("the one replica is the container under its own name");
	let requests = fake.requests.lock().unwrap().clone();
	assert!(
		requests
			.iter()
			.any(|r| r.contains("/containers/custom-web/logs")),
		"{requests:?}"
	);
}
