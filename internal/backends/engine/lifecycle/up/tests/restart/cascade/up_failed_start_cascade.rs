//! A failed start in the same `up` run as a replacement: the dependents of what
//! was replaced still restart, the original error is what `up` returns, and a
//! dependent of the service that failed is not restarted.

use super::super::restart_fixtures::*;
use crate::engine::fake_podman::{self, FakePodman, FakeReply};
use crate::engine::Engine;
use std::collections::HashMap;
use std::sync::Mutex;

/// `web` is replaced and `api` restarts with it. `worker` starts after `web` and
/// its start is refused, so `up` fails after the replacement is done.
const WORKER_FAILS: &str = "services:\n  db:\n    image: alpine:latest\n    pull_policy: never\n  web:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      db:\n        condition: service_started\n  api:\n    image: alpine:latest\n    pull_policy: never\n    pre_stop:\n      - command: stop\n    depends_on:\n      web:\n        condition: service_started\n        restart: true\n  worker:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      web:\n        condition: service_started\n";

/// As [`WORKER_FAILS`], plus `pipe`, which restarts with `web` and also depends on
/// the failed `worker` with `restart: true`.
const PIPE_DEPENDS_ON_FAILED: &str = "services:\n  db:\n    image: alpine:latest\n    pull_policy: never\n  web:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      db:\n        condition: service_started\n  api:\n    image: alpine:latest\n    pull_policy: never\n    pre_stop:\n      - command: stop\n    depends_on:\n      web:\n        condition: service_started\n        restart: true\n  worker:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      web:\n        condition: service_started\n  pipe:\n    image: alpine:latest\n    pull_policy: never\n    pre_stop:\n      - command: stop\n    depends_on:\n      web:\n        condition: service_started\n        restart: true\n      worker:\n        condition: service_started\n        restart: true\n";

/// A daemon where `refused`'s start answers 500 "start refused", every other start
/// succeeds, and every exec finishes with exit zero.
fn refusing_start(listing: Listing, refused: &'static str) -> FakePodman {
	fake_podman::start_replying(move |method, target| {
		if method == "POST" && target.contains(&format!("/containers/{refused}/start")) {
			return FakeReply::Body(500, r#"{"message":"start refused"}"#.to_string());
		}
		if method == "POST" && target.contains("/exec/") && target.ends_with("/start") {
			return FakeReply::ChunkedEnd(Vec::new());
		}
		if method == "POST" && target.contains("/exec") {
			return FakeReply::Body(200, r#"{"Id":"exec-1"}"#.to_string());
		}
		if method == "GET" && target.contains("/exec/") && target.ends_with("/json") {
			return FakeReply::Body(200, r#"{"ExitCode":0}"#.to_string());
		}
		if method == "GET" && target.contains("/containers/json") {
			return FakeReply::Body(200, listing.lock().unwrap().clone());
		}
		if method == "GET" && target.contains("/images/") && target.ends_with("/json") {
			return FakeReply::Body(200, format!(r#"{{"Id":"{CURRENT}"}}"#));
		}
		if method == "GET" {
			return FakeReply::Body(404, r#"{"message":"not found"}"#.to_string());
		}
		FakeReply::Body(200, "{}".to_string())
	})
}

/// `web` stale (so replaced); `db` and `api` running at the hash `up` gave them.
fn stale_web(hashes: &HashMap<String, String>, extra: Vec<serde_json::Value>) -> Listing {
	let listing = Listing::new(Mutex::new("[]".to_string()));
	let mut entries = vec![
		entry("proj-db-1", "db", &hashes["proj-db-1"], "running", false),
		entry("proj-web-1", "web", STALE, "running", false),
		entry("proj-api-1", "api", &hashes["proj-api-1"], "running", false),
	];
	entries.extend(extra);
	set(&listing, entries);
	listing
}

#[tokio::test]
async fn replaced_dependency_restarts_its_dependents_when_a_sibling_fails() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(WORKER_FAILS).expect("parse");
	let hashes = first_up(&file, base.path()).await;

	let fake = refusing_start(stale_web(&hashes, Vec::new()), "proj-worker-1");
	let err = Engine::with_base_dir(fake.client(), "proj".into(), base.path().to_path_buf())
		.up(&file)
		.await
		.expect_err("worker's refused start fails up");
	assert!(
		err.to_string().contains("start refused"),
		"up returns the original error: {err}"
	);
	assert_eq!(
		restarts_of(&fake, "proj-api-1").len(),
		1,
		"api restarts once for the replaced web: {:?}",
		writes(&fake)
	);
}

/// `pipe` requires the failed `worker` and the replaced `web`, both with restart
/// edges. Blocking holds back its start, but its live replica is still bound to the
/// old `web` container this run replaced, so it is restarted once.
#[tokio::test]
async fn dependent_of_the_failed_service_restarts_its_live_replica() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(PIPE_DEPENDS_ON_FAILED).expect("parse");
	let hashes = first_up(&file, base.path()).await;
	let pipe = entry(
		"proj-pipe-1",
		"pipe",
		&hashes["proj-pipe-1"],
		"running",
		false,
	);

	let fake = refusing_start(stale_web(&hashes, vec![pipe]), "proj-worker-1");
	let err = Engine::with_base_dir(fake.client(), "proj".into(), base.path().to_path_buf())
		.up(&file)
		.await
		.expect_err("worker's refused start fails up");
	assert!(err.to_string().contains("start refused"), "{err}");
	assert_eq!(
		restarts_of(&fake, "proj-api-1").len(),
		1,
		"{:?}",
		writes(&fake)
	);
	assert_eq!(
		restarts_of(&fake, "proj-pipe-1").len(),
		1,
		"pipe-1 still points at the replaced web: {:?}",
		writes(&fake)
	);
	assert!(
		!writes(&fake)
			.iter()
			.any(|w| w.ends_with("/proj-pipe-1/start")),
		"pipe is blocked: it is not started: {:?}",
		writes(&fake)
	);
}
