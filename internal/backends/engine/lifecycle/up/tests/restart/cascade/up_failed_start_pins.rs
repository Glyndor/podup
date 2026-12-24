//! The dependents of a failed or replaced service in a run whose start fails:
//! a failed service's dependents are not restarted (over plain and restart edges),
//! the original start error is what `up` returns, and a dependent of a failed
//! service is reported once.

use super::super::restart_fixtures::*;
use crate::engine::fake_podman::{self, FakePodman, FakeReply};
use crate::engine::Engine;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// A `(container, message)` pair: that container's request answers 500 with it.
pub(super) type Refusal = (&'static str, &'static str);

/// A daemon whose starts named in `starts` and restarts named in `restarts` answer
/// 500 with their message. Execs are created as `exec-1`, start cleanly, and exit
/// with `exit`. Creates succeed; the container list is `listing`.
pub(in crate::backends::engine::lifecycle::up::tests::restart) fn daemon(
	listing: Listing,
	starts: &'static [Refusal],
	restarts: &'static [Refusal],
	exit: i32,
) -> FakePodman {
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
		for (name, message) in starts {
			if method == "POST" && target.contains(&format!("/containers/{name}/start")) {
				return FakeReply::Body(500, format!(r#"{{"message":"{message}"}}"#));
			}
		}
		for (name, message) in restarts {
			if method == "POST" && target.contains(&format!("/containers/{name}/restart")) {
				return FakeReply::Body(500, format!(r#"{{"message":"{message}"}}"#));
			}
		}
		if let Some((status, body)) = listed_inspect(&listing, method, target) {
			return FakeReply::Body(status, body);
		}
		if method == "GET" && target.contains("/containers/json") {
			return FakeReply::Body(200, listing.lock().unwrap().clone());
		}
		if method == "GET" && target.contains("/images/") && target.ends_with("/json") {
			return FakeReply::Body(200, format!(r#"{{"Id":"{CURRENT}"}}"#));
		}
		if method == "GET" && (target.contains("/networks") || target.contains("/volumes")) {
			return FakeReply::Body(200, "[]".to_string());
		}
		if method == "DELETE" {
			drop_deleted(&listing, target);
			return FakeReply::Body(200, String::new());
		}
		if method == "GET" {
			return FakeReply::Body(404, r#"{"message":"not found"}"#.to_string());
		}
		FakeReply::Body(200, "{}".to_string())
	})
}

/// The config hashes of a first `up` over an empty daemon whose hooks succeed.
pub(in crate::backends::engine::lifecycle::up::tests::restart) async fn hashes_of(
	file: &crate::compose::types::ComposeFile,
	base: &std::path::Path,
) -> HashMap<String, String> {
	let fake = daemon(Listing::new(Mutex::new("[]".to_string())), &[], &[], 0);
	Engine::with_base_dir(fake.client(), "proj".into(), base.to_path_buf())
		.up(file)
		.await
		.expect("the first up must succeed");
	created_hashes(&fake)
}

fn engine(fake: &FakePodman, base: &std::path::Path) -> Engine {
	Engine::with_base_dir(fake.client(), "proj".into(), base.to_path_buf())
}

/// `db` is replaced and `web` (plain `db` edge) and `pipe` (restart edge on `web`,
/// plain edge on `worker`) depend on it; `worker` starts after `web`.
const PLAIN_EDGE: &str = "services:\n  db:\n    image: alpine:latest\n    pull_policy: never\n  web:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      db:\n        condition: service_started\n        restart: true\n  worker:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      web:\n        condition: service_started\n  pipe:\n    image: alpine:latest\n    pull_policy: never\n    pre_stop:\n      - command: stop\n    depends_on:\n      web:\n        condition: service_started\n        restart: true\n      worker:\n        condition: service_started\n";

#[tokio::test]
async fn plain_edge_to_failed_service_blocks_restart() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(PLAIN_EDGE).expect("parse");
	let hashes = hashes_of(&file, base.path()).await;
	let listing = Listing::new(Mutex::new("[]".to_string()));
	set(
		&listing,
		vec![
			entry("proj-db-1", "db", STALE, "running", false),
			entry("proj-web-1", "web", &hashes["proj-web-1"], "running", false),
			entry(
				"proj-pipe-1",
				"pipe",
				&hashes["proj-pipe-1"],
				"running",
				false,
			),
		],
	);
	let fake = daemon(listing, &[("proj-worker-1", "start refused")], &[], 0);
	let err = engine(&fake, base.path())
		.up(&file)
		.await
		.expect_err("worker's refused start fails up");
	assert!(err.to_string().contains("start refused"), "{err}");
	assert!(
		restarts_of(&fake, "proj-pipe-1").is_empty(),
		"pipe depends on the failed worker: {:?}",
		writes(&fake)
	);
	assert_eq!(
		restarts_of(&fake, "proj-web-1").len(),
		1,
		"{:?}",
		writes(&fake)
	);
}

/// `web` is replaced and `api` restarts with it; `worker` starts after `web`.
const WEB_WORKER_API: &str = "services:\n  web:\n    image: alpine:latest\n    pull_policy: never\n  worker:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      web:\n        condition: service_started\n  api:\n    image: alpine:latest\n    pull_policy: never\n    pre_stop:\n      - command: stop\n    depends_on:\n      web:\n        condition: service_started\n        restart: true\n";

#[tokio::test]
async fn refused_dependent_restart_does_not_replace_the_start_error() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(WEB_WORKER_API).expect("parse");
	let hashes = hashes_of(&file, base.path()).await;
	let listing = Listing::new(Mutex::new("[]".to_string()));
	set(
		&listing,
		vec![
			entry("proj-web-1", "web", STALE, "running", false),
			entry("proj-api-1", "api", &hashes["proj-api-1"], "running", false),
		],
	);
	let fake = daemon(
		listing,
		&[("proj-worker-1", "start refused")],
		&[("proj-api-1", "restart refused")],
		0,
	);
	let err = engine(&fake, base.path())
		.up(&file)
		.await
		.expect_err("worker's refused start fails up");
	let text = err.to_string();
	assert!(text.contains("start refused"), "{text}");
	assert!(!text.contains("restart refused"), "{text}");
	assert_eq!(
		restarts_of(&fake, "proj-api-1").len(),
		1,
		"api is attempted once: {:?}",
		writes(&fake)
	);
}

/// `db` is replaced; `web` restarts with it, and `worker` starts after `web`.
const DB_WEB_WORKER: &str = "services:\n  db:\n    image: alpine:latest\n    pull_policy: never\n  web:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      db:\n        condition: service_started\n        restart: true\n  worker:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      web:\n        condition: service_started\n";

#[tokio::test]
async fn refused_cascade_restart_is_logged_after_a_failed_start() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(DB_WEB_WORKER).expect("parse");
	let hashes = hashes_of(&file, base.path()).await;
	let listing = Listing::new(Mutex::new("[]".to_string()));
	set(
		&listing,
		vec![
			entry("proj-db-1", "db", STALE, "running", false),
			entry("proj-web-1", "web", &hashes["proj-web-1"], "running", false),
		],
	);
	let logs = Arc::new(Mutex::new(Vec::new()));
	let _guard = tracing::subscriber::set_default(crate::ui::log::capture(logs.clone()));
	tracing::callsite::rebuild_interest_cache();
	let _serial = super::super::LOG_CAPTURE.lock().await;
	let fake = daemon(
		listing,
		&[("proj-worker-1", "start refused")],
		&[("proj-web-1", "restart refused")],
		0,
	);
	let err = engine(&fake, base.path())
		.up(&file)
		.await
		.expect_err("worker's refused start fails up");
	let text = err.to_string();
	assert!(
		text.contains("start refused") && !text.contains("restart refused"),
		"{text}"
	);
	let log = String::from_utf8(logs.lock().unwrap().clone()).unwrap();
	assert!(
		log.contains("restart of dependents after a failed start"),
		"{log}"
	);
}

/// `web` scales to two; `api` depends on it with a restart edge.
const WEB_SCALED_API: &str = "services:\n  web:\n    image: alpine:latest\n    pull_policy: never\n    scale: 2\n  api:\n    image: alpine:latest\n    pull_policy: never\n    pre_stop:\n      - command: stop\n    depends_on:\n      web:\n        condition: service_started\n        restart: true\n";

/// `web` scales to two and `api` requires it with a restart edge. `web-1` is
/// replaced, then the create of `web-2` is refused, so `web` fails and `api` is
/// blocked. `api-1` is still live on the old `web-1`: its cause was replaced, so it
/// is restarted once. Blocking holds back starts and creates, never a live replica
/// that still points at a container this run removed or replaced.
#[tokio::test]
async fn failed_replica_of_a_replaced_service_restarts_its_blocked_dependents() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(WEB_SCALED_API).expect("parse");
	let first = super::super::post_start_daemon::Local::with(vec![], "[]", None, None);
	Engine::with_base_dir(first.client(), "proj".into(), base.path().to_path_buf())
		.up(&file)
		.await
		.expect("the first up succeeds");
	let hashes = first.created_hashes();
	drop(first);
	let listing = serde_json::Value::Array(vec![
		entry("proj-web-1", "web", STALE, "running", false),
		entry("proj-api-1", "api", &hashes["proj-api-1"], "running", false),
	])
	.to_string();
	let local =
		super::super::post_start_daemon::Local::with(vec![], &listing, Some("proj-web-2"), None);
	let err = Engine::with_base_dir(local.client(), "proj".into(), base.path().to_path_buf())
		.up(&file)
		.await
		.expect_err("web-2's refused create fails up");
	assert!(err.to_string().contains("create refused"), "{err}");
	assert_eq!(
		local.count("/containers/proj-api-1/restart"),
		1,
		"api-1 still points at the removed web-1 container"
	);
	assert!(
		!local.requested("/containers/proj-api-1/start") && !local.bodied("proj-api"),
		"api is blocked: no api container is created or started"
	);
}

/// `db` is replaced and `web` (scaled to two, plain `api` edge) restarts with it;
/// the create of `web-2` is refused.
const DB_WEB_SCALED: &str = "services:\n  db:\n    image: alpine:latest\n    pull_policy: never\n  web:\n    image: alpine:latest\n    pull_policy: never\n    scale: 2\n    depends_on:\n      db:\n        condition: service_started\n        restart: true\n  api:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      web:\n        condition: service_started\n";

/// The create of `web-2` is refused, so `web` fails. `web-1` was kept and still
/// points at the removed `db` container, so it is restarted once: a failed service
/// is not blocked from restarting its own live replicas, only the services that
/// depend on it are. (This test used to assert zero restarts.)
#[tokio::test]
async fn refused_create_of_a_replica_still_restarts_its_kept_replica() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(DB_WEB_SCALED).expect("parse");
	let first = super::super::post_start_daemon::Local::with(vec![], "[]", None, None);
	Engine::with_base_dir(first.client(), "proj".into(), base.path().to_path_buf())
		.up(&file)
		.await
		.expect("the first up succeeds");
	let hashes = first.created_hashes();
	drop(first);
	let listing = serde_json::Value::Array(vec![
		entry("proj-db-1", "db", STALE, "running", false),
		entry("proj-web-1", "web", &hashes["proj-web-1"], "running", false),
	])
	.to_string();
	let local =
		super::super::post_start_daemon::Local::with(vec![], &listing, Some("proj-web-2"), None);
	let err = Engine::with_base_dir(local.client(), "proj".into(), base.path().to_path_buf())
		.up(&file)
		.await
		.expect_err("web-2's refused create fails up");
	assert!(err.to_string().contains("create refused"), "{err}");
	assert_eq!(
		local.count("/containers/proj-web-1/restart"),
		1,
		"web-1 still points at the removed db container"
	);
}

/// `db` is replaced; `web` and `pipe` restart with it. `worker` starts after `web`
/// and its start is refused, so `pipe` depends on a failed service through a
/// plain edge and `web` is an independent branch.
const CHAIN: &str = "services:\n  db:\n    image: alpine:latest\n    pull_policy: never\n  web:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      db:\n        condition: service_started\n        restart: true\n  worker:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      web:\n        condition: service_started\n  pipe:\n    image: alpine:latest\n    pull_policy: never\n    pre_stop:\n      - command: stop\n    depends_on:\n      db:\n        condition: service_started\n        restart: true\n      worker:\n        condition: service_started\n        restart: true\n";

/// `pipe` requires the replaced `db` and the failed `worker`, both with restart
/// edges. Its start is held back, but its live replica is still bound to the old
/// `db` container, so it is restarted once.
#[tokio::test]
async fn restart_edge_to_failed_service_restarts_a_live_dependent_of_a_cause() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(CHAIN).expect("parse");
	let hashes = hashes_of(&file, base.path()).await;
	let listing = Listing::new(Mutex::new("[]".to_string()));
	set(
		&listing,
		vec![
			entry("proj-db-1", "db", STALE, "running", false),
			entry("proj-web-1", "web", &hashes["proj-web-1"], "running", false),
			entry(
				"proj-pipe-1",
				"pipe",
				&hashes["proj-pipe-1"],
				"running",
				false,
			),
		],
	);
	let fake = daemon(listing, &[("proj-worker-1", "start refused")], &[], 0);
	engine(&fake, base.path())
		.up(&file)
		.await
		.expect_err("worker's refused start fails up");
	assert_eq!(
		restarts_of(&fake, "proj-pipe-1").len(),
		1,
		"pipe-1 still points at the replaced db: {:?}",
		writes(&fake)
	);
	assert!(
		!writes(&fake)
			.iter()
			.any(|w| w.ends_with("/proj-pipe-1/start")),
		"pipe is blocked: it is not started: {:?}",
		writes(&fake)
	);
	assert_eq!(
		restarts_of(&fake, "proj-web-1").len(),
		1,
		"{:?}",
		writes(&fake)
	);
}

/// The cascade's final listing fails on the failure exit too: `up` returns the
/// original start error and warns about the listing, it does not report the
/// listing's error.
#[tokio::test]
async fn a_failing_cascade_listing_after_a_failed_start_keeps_the_start_error() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(DB_WEB_WORKER).expect("parse");
	let hashes = hashes_of(&file, base.path()).await;
	let listing = Listing::new(Mutex::new("[]".to_string()));
	set(
		&listing,
		vec![
			entry("proj-db-1", "db", STALE, "running", false),
			entry("proj-web-1", "web", &hashes["proj-web-1"], "running", false),
		],
	);
	let logs = Arc::new(Mutex::new(Vec::new()));
	let _guard = tracing::subscriber::set_default(crate::ui::log::capture(logs.clone()));
	tracing::callsite::rebuild_interest_cache();
	let _serial = super::super::LOG_CAPTURE.lock().await;
	// The listing answers 500 once the run has created something.
	let created = Arc::new(std::sync::atomic::AtomicBool::new(false));
	let seen_create = created.clone();
	let fake = fake_podman::start(move |method, target| {
		if method == "POST" && target.contains("/containers/create") {
			seen_create.store(true, std::sync::atomic::Ordering::SeqCst);
		}
		if method == "POST" && target.contains("/proj-worker-1/start") {
			return (500, r#"{"message":"start refused"}"#.to_string());
		}
		if method == "POST" && target.contains("/exec/") && target.ends_with("/start") {
			return (200, String::new());
		}
		if let Some((status, body)) = listed_inspect(&listing, method, target) {
			return (status, body);
		}
		if method == "GET" && target.contains("/containers/json") {
			if seen_create.load(std::sync::atomic::Ordering::SeqCst) {
				return (500, r#"{"message":"listing broke"}"#.to_string());
			}
			return (200, listing.lock().unwrap().clone());
		}
		if method == "GET" && target.contains("/images/") && target.ends_with("/json") {
			return (200, format!(r#"{{"Id":"{CURRENT}"}}"#));
		}
		match method {
			"POST" => (200, "{}".to_string()),
			"DELETE" => {
				drop_deleted(&listing, target);
				(200, String::new())
			}
			_ => (404, r#"{"message":"not found"}"#.to_string()),
		}
	});
	let err = engine(&fake, base.path())
		.up(&file)
		.await
		.expect_err("worker's refused start fails up");
	assert!(err.to_string().contains("start refused"), "{err}");
	let log = String::from_utf8(logs.lock().unwrap().clone()).unwrap();
	assert!(
		log.contains("restart of dependents after a failed start"),
		"{log}"
	);
}
