//! The failure policy of `up`'s restart cascade: an optional service's restart
//! failure is a warning, and a required one fails `up`, skips its downstream
//! cascade services once each, and lets unrelated branches finish. The direct
//! `restart` command keeps its own policy.

use super::super::restart_fixtures::*;
use crate::engine::Engine;
use crate::ui::progress::capture::Capture;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// `db` is replaced; `web` and `api` restart with it. `api` declares `web` as
/// required or optional, and has a `pre_stop` hook so a skipped `api` shows as
/// no exec request.
fn graph(api_requires_web: bool) -> String {
	let required = if api_requires_web {
		"        required: true\n"
	} else {
		"        required: false\n"
	};
	format!(
		"services:\n  db:\n    image: alpine:latest\n    pull_policy: never\n  web:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      db:\n        condition: service_started\n        restart: true\n  api:\n    image: alpine:latest\n    pull_policy: never\n    pre_stop:\n      - command: stop\n    depends_on:\n      db:\n        condition: service_started\n        restart: true\n      web:\n        condition: service_started\n        restart: true\n{required}"
	)
}

/// `db` stale; every other service running with the hash `up` gave it.
fn stale_db(hashes: &HashMap<String, String>) -> Listing {
	let listing = Listing::new(Mutex::new("[]".to_string()));
	set(
		&listing,
		vec![
			entry("proj-db-1", "db", STALE, "running", false),
			entry("proj-web-1", "web", &hashes["proj-web-1"], "running", false),
			entry("proj-api-1", "api", &hashes["proj-api-1"], "running", false),
		],
	);
	listing
}

fn logged(logs: &Arc<Mutex<Vec<u8>>>) -> String {
	String::from_utf8(logs.lock().unwrap().clone()).unwrap()
}

fn engine(fake: &crate::engine::fake_podman::FakePodman, base: &std::path::Path) -> Engine {
	Engine::with_base_dir(fake.client(), "proj".into(), base.to_path_buf())
}

#[tokio::test]
async fn optional_cascade_failure_warns_and_continues() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(&graph(false)).expect("parse");
	let hashes = first_up(&file, base.path()).await;

	// All succeed: web restarts before api, which depends on it.
	let fake = host(stale_db(&hashes));
	engine(&fake, base.path())
		.up(&file)
		.await
		.expect("up must succeed");
	assert_eq!(
		restarts_of(&fake, "proj-web-1").len(),
		1,
		"{:?}",
		writes(&fake)
	);
	assert_eq!(
		restarts_of(&fake, "proj-api-1").len(),
		1,
		"{:?}",
		writes(&fake)
	);
	let seen = writes(&fake);
	let web_at = seen
		.iter()
		.position(|r| r.contains("/proj-web-1/restart"))
		.expect("web restarts");
	let api_at = seen
		.iter()
		.position(|r| r.contains("/proj-api-1/restart"))
		.expect("api restarts");
	assert!(web_at < api_at, "web precedes api: {seen:?}");

	// web's restart is refused: a warning, and api still restarts.
	let logs = Arc::new(Mutex::new(Vec::new()));
	let _guard = tracing::subscriber::set_default(crate::ui::log::capture(logs.clone()));
	// A thread that installs its own capture rebuilds the callsite cache, so a
	// callsite first seen by another test thread still reaches this subscriber.
	tracing::callsite::rebuild_interest_cache();
	let _serial = super::super::LOG_CAPTURE.lock().await;
	let fake = host_refusing_restart_of(stale_db(&hashes), "proj-web-1");
	engine(&fake, base.path())
		.up(&file)
		.await
		.expect("an optional cascade failure is a warning");
	assert_eq!(
		restarts_of(&fake, "proj-web-1").len(),
		1,
		"{:?}",
		writes(&fake)
	);
	assert_eq!(
		restarts_of(&fake, "proj-api-1").len(),
		1,
		"{:?}",
		writes(&fake)
	);
	let text = logged(&logs);
	assert_eq!(
		text.matches("optional service web did not restart").count(),
		1,
		"{text}"
	);
	assert!(text.contains("restart refused"), "{text}");
	assert_eq!(text.matches("service api skipped").count(), 0, "{text}");
}

#[tokio::test]
async fn required_cascade_failure_skips_dependent() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(&graph(true)).expect("parse");
	let hashes = first_up(&file, base.path()).await;
	let logs = Arc::new(Mutex::new(Vec::new()));
	let _guard = tracing::subscriber::set_default(crate::ui::log::capture(logs.clone()));
	// A thread that installs its own capture rebuilds the callsite cache, so a
	// callsite first seen by another test thread still reaches this subscriber.
	tracing::callsite::rebuild_interest_cache();
	let _serial = super::super::LOG_CAPTURE.lock().await;
	let capture = Capture::start();

	let fake = host_refusing_restart_of(stale_db(&hashes), "proj-web-1");
	let err = engine(&fake, base.path())
		.up(&file)
		.await
		.expect_err("a required cascade failure fails up");
	assert!(err.to_string().contains("restart refused"), "{err}");
	assert!(
		restarts_of(&fake, "proj-api-1").is_empty(),
		"{:?}",
		writes(&fake)
	);
	assert!(
		!writes(&fake).iter().any(|r| r.contains("/proj-api-1/exec")),
		"a skipped api runs no hook: {:?}",
		writes(&fake)
	);
	let text = logged(&logs);
	assert_eq!(text.matches("service api skipped").count(), 1, "{text}");
	assert!(
		capture
			.verbs()
			.iter()
			.any(|(_, name, verb)| name == "proj-api-1" && verb == "Skipped"),
		"api's row closes as Skipped"
	);
}

#[tokio::test]
async fn required_cascade_failure_blocks_a_diamond_once() {
	let base = tempfile::tempdir().expect("tempdir");
	// db causes web, left, right and end to enter the plan; left and right depend
	// on web, and end depends on both.
	let yaml = "services:\n  db:\n    image: alpine:latest\n    pull_policy: never\n  web:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      db:\n        condition: service_started\n        restart: true\n  left:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      db:\n        condition: service_started\n        restart: true\n      web:\n        condition: service_started\n        restart: true\n  right:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      db:\n        condition: service_started\n        restart: true\n      web:\n        condition: service_started\n        restart: true\n  end:\n    image: alpine:latest\n    pull_policy: never\n    pre_stop:\n      - command: stop\n    depends_on:\n      db:\n        condition: service_started\n        restart: true\n      left:\n        condition: service_started\n        restart: true\n      right:\n        condition: service_started\n        restart: true\n";
	let file = crate::parse_str(yaml).expect("parse");
	let hashes = first_up(&file, base.path()).await;
	let listing = Listing::new(Mutex::new("[]".to_string()));
	set(
		&listing,
		vec![
			entry("proj-db-1", "db", STALE, "running", false),
			entry("proj-web-1", "web", &hashes["proj-web-1"], "running", false),
			entry(
				"proj-left-1",
				"left",
				&hashes["proj-left-1"],
				"running",
				false,
			),
			entry(
				"proj-right-1",
				"right",
				&hashes["proj-right-1"],
				"running",
				false,
			),
			entry("proj-end-1", "end", &hashes["proj-end-1"], "running", false),
		],
	);
	let logs = Arc::new(Mutex::new(Vec::new()));
	let _guard = tracing::subscriber::set_default(crate::ui::log::capture(logs.clone()));
	// A thread that installs its own capture rebuilds the callsite cache, so a
	// callsite first seen by another test thread still reaches this subscriber.
	tracing::callsite::rebuild_interest_cache();
	let _serial = super::super::LOG_CAPTURE.lock().await;
	let fake = host_refusing_restart_of(listing, "proj-web-1");

	engine(&fake, base.path())
		.up(&file)
		.await
		.expect_err("web's refusal is required here");
	for name in ["left", "right", "end"] {
		assert!(
			restarts_of(&fake, &format!("proj-{name}-1")).is_empty(),
			"{name} is skipped: {:?}",
			writes(&fake)
		);
	}
	let text = logged(&logs);
	for name in ["left", "right", "end"] {
		assert_eq!(
			text.matches(&format!("service {name} skipped")).count(),
			1,
			"{name} is reported once: {text}"
		);
	}
}

#[tokio::test]
async fn required_cascade_failure_crosses_unplanned_intermediate() {
	let base = tempfile::tempdir().expect("tempdir");
	// web and end restart with db. middle depends on web without restart, and
	// end depends on middle: middle is not in the plan but still carries the failure.
	let yaml = "services:\n  db:\n    image: alpine:latest\n    pull_policy: never\n  web:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      db:\n        condition: service_started\n        restart: true\n  middle:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      web:\n        condition: service_started\n  end:\n    image: alpine:latest\n    pull_policy: never\n    pre_stop:\n      - command: stop\n    depends_on:\n      db:\n        condition: service_started\n        restart: true\n      middle:\n        condition: service_started\n";
	let file = crate::parse_str(yaml).expect("parse");
	let hashes = first_up(&file, base.path()).await;
	let listing = Listing::new(Mutex::new("[]".to_string()));
	set(
		&listing,
		vec![
			entry("proj-db-1", "db", STALE, "running", false),
			entry("proj-web-1", "web", &hashes["proj-web-1"], "running", false),
			entry(
				"proj-middle-1",
				"middle",
				&hashes["proj-middle-1"],
				"running",
				false,
			),
			entry("proj-end-1", "end", &hashes["proj-end-1"], "running", false),
		],
	);
	let logs = Arc::new(Mutex::new(Vec::new()));
	let _guard = tracing::subscriber::set_default(crate::ui::log::capture(logs.clone()));
	// A thread that installs its own capture rebuilds the callsite cache, so a
	// callsite first seen by another test thread still reaches this subscriber.
	tracing::callsite::rebuild_interest_cache();
	let _serial = super::super::LOG_CAPTURE.lock().await;
	let fake = host_refusing_restart_of(listing, "proj-web-1");

	engine(&fake, base.path())
		.up(&file)
		.await
		.expect_err("web's refusal is required here");
	assert!(
		restarts_of(&fake, "proj-end-1").is_empty(),
		"end is skipped across middle: {:?}",
		writes(&fake)
	);
	assert!(restarts_of(&fake, "proj-middle-1").is_empty());
	let text = logged(&logs);
	assert_eq!(text.matches("service end skipped").count(), 1, "{text}");
	assert_eq!(text.matches("service middle skipped").count(), 0, "{text}");
}

#[tokio::test]
async fn required_cascade_failure_finishes_independent_branches() {
	let base = tempfile::tempdir().expect("tempdir");
	let yaml = "services:\n  db:\n    image: alpine:latest\n    pull_policy: never\n  web:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      db:\n        condition: service_started\n        restart: true\n  api:\n    image: alpine:latest\n    pull_policy: never\n    pre_stop:\n      - command: stop\n    depends_on:\n      db:\n        condition: service_started\n        restart: true\n      web:\n        condition: service_started\n        restart: true\n        required: true\n  worker:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      db:\n        condition: service_started\n        restart: true\n";
	let file = crate::parse_str(yaml).expect("parse");
	let hashes = first_up(&file, base.path()).await;
	let listing = Listing::new(Mutex::new("[]".to_string()));
	set(
		&listing,
		vec![
			entry("proj-db-1", "db", STALE, "running", false),
			entry("proj-web-1", "web", &hashes["proj-web-1"], "running", false),
			entry("proj-api-1", "api", &hashes["proj-api-1"], "running", false),
			entry(
				"proj-worker-1",
				"worker",
				&hashes["proj-worker-1"],
				"running",
				false,
			),
		],
	);
	let fake = host_refusing_restart_of(listing, "proj-web-1");

	engine(&fake, base.path())
		.up(&file)
		.await
		.expect_err("web's refusal fails up");
	assert!(
		restarts_of(&fake, "proj-api-1").is_empty(),
		"{:?}",
		writes(&fake)
	);
	assert_eq!(
		restarts_of(&fake, "proj-worker-1").len(),
		1,
		"{:?}",
		writes(&fake)
	);
}

#[tokio::test]
async fn mixed_consumers_make_cascade_failure_required() {
	let base = tempfile::tempdir().expect("tempdir");
	// api consumes web optionally, worker consumes it as required; both restart with db.
	let mixed = "services:\n  db:\n    image: alpine:latest\n    pull_policy: never\n  web:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      db:\n        condition: service_started\n        restart: true\n  api:\n    image: alpine:latest\n    pull_policy: never\n    pre_stop:\n      - command: stop\n    depends_on:\n      db:\n        condition: service_started\n        restart: true\n      web:\n        condition: service_started\n        restart: true\n        required: false\n  worker:\n    image: alpine:latest\n    pull_policy: never\n    pre_stop:\n      - command: stop\n    depends_on:\n      db:\n        condition: service_started\n        restart: true\n      web:\n        condition: service_started\n        restart: true\n";
	let file = crate::parse_str(mixed).expect("parse");
	let hashes = first_up(&file, base.path()).await;
	let listing = Listing::new(Mutex::new("[]".to_string()));
	set(
		&listing,
		vec![
			entry("proj-db-1", "db", STALE, "running", false),
			entry("proj-web-1", "web", &hashes["proj-web-1"], "running", false),
			entry("proj-api-1", "api", &hashes["proj-api-1"], "running", false),
			entry(
				"proj-worker-1",
				"worker",
				&hashes["proj-worker-1"],
				"running",
				false,
			),
		],
	);
	let logs = Arc::new(Mutex::new(Vec::new()));
	let _guard = tracing::subscriber::set_default(crate::ui::log::capture(logs.clone()));
	// A thread that installs its own capture rebuilds the callsite cache, so a
	// callsite first seen by another test thread still reaches this subscriber.
	tracing::callsite::rebuild_interest_cache();
	let _serial = super::super::LOG_CAPTURE.lock().await;
	let fake = host_refusing_restart_of(listing, "proj-web-1");

	engine(&fake, base.path())
		.up(&file)
		.await
		.expect_err("one required consumer makes web's failure fatal");
	let text = logged(&logs);
	for name in ["api", "worker"] {
		assert_eq!(
			text.matches(&format!("service {name} skipped")).count(),
			1,
			"{name} is skipped once: {text}"
		);
	}

	// A consumer behind an inactive profile does not make an optional web required.
	let profiled = "services:\n  db:\n    image: alpine:latest\n    pull_policy: never\n  web:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      db:\n        condition: service_started\n        restart: true\n  api:\n    image: alpine:latest\n    pull_policy: never\n    pre_stop:\n      - command: stop\n    depends_on:\n      db:\n        condition: service_started\n        restart: true\n      web:\n        condition: service_started\n        restart: true\n        required: false\n  debug:\n    image: alpine:latest\n    pull_policy: never\n    profiles: [debug]\n    depends_on:\n      web:\n        condition: service_started\n        restart: true\n";
	let file = crate::parse_str(profiled).expect("parse");
	let fake = host_refusing_restart_of(stale_db(&hashes), "proj-web-1");
	engine(&fake, base.path())
		.up(&file)
		.await
		.expect("an optional web stays optional when only an inactive consumer requires it");
	assert_eq!(
		restarts_of(&fake, "proj-api-1").len(),
		1,
		"{:?}",
		writes(&fake)
	);
}

#[tokio::test]
async fn paused_replica_does_not_hide_optional_failure() {
	let base = tempfile::tempdir().expect("tempdir");
	let scaled = graph(false).replace(
		"  web:\n    image: alpine:latest\n    pull_policy: never\n",
		"  web:\n    image: alpine:latest\n    pull_policy: never\n    scale: 2\n",
	);
	let file = crate::parse_str(&scaled).expect("parse");
	let hashes = first_up(&file, base.path()).await;
	let listing = Listing::new(Mutex::new("[]".to_string()));
	set(
		&listing,
		vec![
			entry("proj-db-1", "db", STALE, "running", false),
			entry("proj-web-1", "web", &hashes["proj-web-1"], "running", false),
			entry("proj-web-2", "web", &hashes["proj-web-2"], "paused", false),
			entry("proj-api-1", "api", &hashes["proj-api-1"], "running", false),
		],
	);
	let logs = Arc::new(Mutex::new(Vec::new()));
	let _guard = tracing::subscriber::set_default(crate::ui::log::capture(logs.clone()));
	// A thread that installs its own capture rebuilds the callsite cache, so a
	// callsite first seen by another test thread still reaches this subscriber.
	tracing::callsite::rebuild_interest_cache();
	let _serial = super::super::LOG_CAPTURE.lock().await;
	let fake = host_refusing_restart_of(listing, "proj-web-1");

	Engine::with_base_dir(fake.client(), "proj".into(), base.path().to_path_buf())
		.up_with_options(
			&file,
			false,
			&[],
			&["db".to_string()],
			false,
			true,
			false,
			false,
		)
		.await
		.expect("an optional web failure does not fail up");
	assert_eq!(
		restarts_of(&fake, "proj-web-1").len(),
		1,
		"{:?}",
		writes(&fake)
	);
	assert!(
		restarts_of(&fake, "proj-web-2").is_empty(),
		"{:?}",
		writes(&fake)
	);
	assert!(
		!writes(&fake).iter().any(|r| r.contains("/proj-web-2/exec")),
		"the paused replica runs no hook"
	);
	assert_eq!(
		restarts_of(&fake, "proj-api-1").len(),
		1,
		"{:?}",
		writes(&fake)
	);
	let text = logged(&logs);
	assert_eq!(
		text.matches("optional service web did not restart").count(),
		1,
		"{text}"
	);
}

#[tokio::test]
async fn direct_restart_keeps_its_existing_error_policy() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(&graph(false)).expect("parse");
	let hashes = first_up(&file, base.path()).await;

	// `up` with an optional web failure succeeds under the new policy.
	let fake = host_refusing_restart_of(stale_db(&hashes), "proj-web-1");
	engine(&fake, base.path())
		.up(&file)
		.await
		.expect("up succeeds under the optional policy");

	// Direct restart still returns the refusal, and still restarts api after it.
	let listing = Listing::new(Mutex::new("[]".to_string()));
	set(
		&listing,
		vec![
			entry("proj-db-1", "db", &hashes["proj-db-1"], "running", false),
			entry("proj-web-1", "web", &hashes["proj-web-1"], "running", false),
			entry("proj-api-1", "api", &hashes["proj-api-1"], "running", false),
		],
	);
	let fake = host_refusing_restart_of(listing, "proj-web-1");
	let err = engine(&fake, base.path())
		.restart(&file, None)
		.await
		.expect_err("a direct restart still returns the refusal");
	assert!(err.to_string().contains("restart refused"), "{err}");
	assert_eq!(
		restarts_of(&fake, "proj-api-1").len(),
		1,
		"restart continues through the levels: {:?}",
		writes(&fake)
	);
}
