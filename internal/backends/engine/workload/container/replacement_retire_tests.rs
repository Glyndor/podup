//! What a replacement does when the old container is stopped, removed or renamed
//! and the daemon answers otherwise than the happy path.

use std::sync::{Arc, Mutex};

use super::tests::request_position;
use crate::engine::Engine;

/// The daemon of a replacement of a running `proj-web-1`: the name is held by a
/// container of this project and no staged leftover exists. The stop answers
/// `stop`, the rename answers `rename`, and everything else succeeds.
fn retire_daemon(
	stop: (u16, &'static str),
	rename: (u16, &'static str),
) -> crate::engine::fake_podman::FakePodman {
	crate::engine::fake_podman::start(move |method, target| {
		if method == "GET" && target.contains("/containers/proj-web-1-podup-new/json") {
			(404, r#"{"message":"no such container"}"#.to_string())
		} else if method == "GET" && target.contains("/containers/proj-web-1/json") {
			(
				200,
				r#"{"Mounts":[],"Config":{"Labels":{"podup.project":"proj"}}}"#.to_string(),
			)
		} else if method == "POST" && target.contains("/containers/create") {
			(200, r#"{"Id":"new1","Warnings":[]}"#.to_string())
		} else if method == "POST" && target.contains("/stop") {
			(stop.0, stop.1.to_string())
		} else if method == "POST" && target.contains("/rename") {
			(rename.0, rename.1.to_string())
		} else if method == "DELETE" || target.contains("/start") {
			(200, String::new())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	})
}

/// A replacement of a running container whose stop the daemon refuses with a
/// server error, or finds already gone (404): either way the old container is
/// removed, the replacement takes its name and starts. Only the refused stop is
/// logged as a warning.
#[cfg(unix)]
#[tokio::test]
async fn a_stop_that_fails_or_finds_nothing_does_not_stop_the_replacement() {
	let cases = [
		((500, r#"{"message":"stop refused"}"#), true),
		((404, r#"{"message":"no such container"}"#), false),
	];
	for ((status, body), warns) in cases {
		let fake = retire_daemon((status, body), (200, ""));
		let bytes = Arc::new(Mutex::new(Vec::new()));
		let _guard = tracing::subscriber::set_default(crate::ui::log::capture(bytes.clone()));
		tracing::callsite::rebuild_interest_cache();
		let e = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
		let file = crate::parse_str("services:\n  web:\n    image: img\n").unwrap();
		e.create_and_start(
			"proj-web-1",
			"web",
			&file.services["web"],
			&file,
			true,
			&std::collections::BTreeMap::new(),
		)
		.await
		.unwrap_or_else(|err| panic!("a stop answering {status} must not fail up: {err}"));
		let requests = fake.requests.lock().unwrap().clone();
		let stop = request_position(&requests, "/containers/proj-web-1/stop?timeout=10");
		let remove = request_position(&requests, "DELETE ");
		let rename = request_position(
			&requests,
			"/containers/proj-web-1-podup-new/rename?name=proj-web-1",
		);
		let start = request_position(&requests, "/containers/proj-web-1/start");
		assert!(
			stop < remove && remove < rename && rename < start,
			"stop {status}: the order must be stop, remove, rename, start: {requests:?}"
		);
		let log = String::from_utf8(bytes.lock().unwrap().clone()).unwrap();
		assert_eq!(
			log.contains("could not stop proj-web-1"),
			warns,
			"stop {status}: the warning is written only for a stop that failed: {log}"
		);
	}
}

/// A replacement whose rename the daemon refuses fails with the daemon's error,
/// keeps the staging name, and starts nothing: the container it would have
/// replaced is already gone, so nothing may be started under a name it does not hold.
#[cfg(unix)]
#[tokio::test]
async fn a_refused_rename_fails_the_replacement_and_starts_nothing() {
	let fake = retire_daemon((200, ""), (500, r#"{"message":"rename refused"}"#));
	let e = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let file = crate::parse_str("services:\n  web:\n    image: img\n").unwrap();
	let err = e
		.create_and_start(
			"proj-web-1",
			"web",
			&file.services["web"],
			&file,
			true,
			&std::collections::BTreeMap::new(),
		)
		.await
		.expect_err("a refused rename must fail the replacement");
	assert!(
		matches!(err, crate::error::ComposeError::Podman(_)),
		"the daemon's refusal is the error reported: {err}"
	);
	let requests = fake.requests.lock().unwrap().clone();
	let rename = request_position(&requests, "/rename?name=proj-web-1");
	assert!(
		requests.iter().skip(rename).all(|r| !r.contains("/start")),
		"nothing is started after a refused rename: {requests:?}"
	);
}

/// A staged container of this project and a free real name: the replacement is
/// created under the real name, and the leftover is removed only after that create.
#[cfg(unix)]
#[tokio::test]
async fn a_leftover_beside_a_free_name_is_removed_after_the_create_under_the_real_name() {
	let fake = crate::engine::fake_podman::start(|method, target| {
		if method == "GET" && target.contains("/containers/proj-web-1-podup-new/json") {
			(
				200,
				r#"{"Mounts":[],"Config":{"Labels":{"podup.project":"proj"}}}"#.to_string(),
			)
		} else if method == "POST" && target.contains("/containers/create") {
			(200, r#"{"Id":"new1","Warnings":[]}"#.to_string())
		} else if method == "DELETE" || target.contains("/start") {
			(200, String::new())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let e = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let file = crate::parse_str("services:\n  web:\n    image: img\n").unwrap();
	e.create_and_start(
		"proj-web-1",
		"web",
		&file.services["web"],
		&file,
		true,
		&std::collections::BTreeMap::new(),
	)
	.await
	.expect("the replacement is created under the free name");
	let requests = fake.requests.lock().unwrap().clone();
	let bodies = fake.bodies.lock().unwrap().clone();
	let create = request_position(&requests, "/containers/create");
	let body: serde_json::Value =
		serde_json::from_slice(&bodies[create]).expect("the create carries a JSON body");
	assert_eq!(body["name"], "proj-web-1", "{requests:?}");
	let remove = request_position(&requests, "DELETE ");
	assert!(
		create < remove && requests[remove].contains("/containers/proj-web-1-podup-new"),
		"the leftover is removed after the create, not before it: {requests:?}"
	);
}
