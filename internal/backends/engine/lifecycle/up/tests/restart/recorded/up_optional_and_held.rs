//! Optional and tolerated failures in a run with a replaced service, the
//! explicit-target rule of the cascade, the recording of a replacement whose hook
//! fails, a cancelled service's kept replica, and the two names a one-off or
//! another service can hold.

use super::super::cascade::up_failed_start_pins::{daemon, hashes_of};
use super::super::post_start_daemon::{until_signalled, Hook, Local};
use super::super::restart_fixtures::*;
use crate::engine::fake_podman::FakePodman;
use crate::engine::lifecycle::ExistingContainer;
use crate::engine::Engine;
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::{pin, Pin};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::Notify;

fn engine(fake: &FakePodman, base: &std::path::Path) -> Engine {
	Engine::with_base_dir(fake.client(), "proj".into(), base.to_path_buf())
}

/// `db` is replaced; `worker` depends on `db` and its start is refused; `api`
/// restarts with `db` and declares `worker` optional.
const TOLERATED_WORKER: &str = "services:\n  db:\n    image: alpine:latest\n    pull_policy: never\n  worker:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      db:\n        condition: service_started\n  api:\n    image: alpine:latest\n    pull_policy: never\n    pre_stop:\n      - command: stop\n    depends_on:\n      db:\n        condition: service_started\n        restart: true\n      worker:\n        condition: service_started\n        required: false\n";

/// `db` is replaced; `web` depends on `db` and its start is refused; `api` restarts
/// with `db` and declares `web` optional.
const TOLERATED_WEB: &str = "services:\n  db:\n    image: alpine:latest\n    pull_policy: never\n  web:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      db:\n        condition: service_started\n  api:\n    image: alpine:latest\n    pull_policy: never\n    pre_stop:\n      - command: stop\n    depends_on:\n      db:\n        condition: service_started\n        restart: true\n      web:\n        condition: service_started\n        required: false\n";

#[tokio::test]
async fn optional_failed_start_does_not_block_its_dependents() {
	let logs = Arc::new(Mutex::new(Vec::new()));
	let _guard = tracing::subscriber::set_default(crate::ui::log::capture(logs.clone()));
	tracing::callsite::rebuild_interest_cache();
	let _serial = super::super::LOG_CAPTURE.lock().await;
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(TOLERATED_WORKER).expect("parse");
	let hashes = hashes_of(&file, base.path()).await;
	let listing = Listing::new(Mutex::new("[]".to_string()));
	set(
		&listing,
		vec![
			entry("proj-db-1", "db", STALE, "running", false),
			entry("proj-api-1", "api", &hashes["proj-api-1"], "running", false),
		],
	);
	let fake = daemon(listing, &[("proj-worker-1", "start refused")], &[], 0);
	// The premise of "a tolerated failure blocks its dependents" is the reverse of
	// what the code documents: an optional dependency releases its dependents.
	engine(&fake, base.path())
		.up(&file)
		.await
		.expect("an optional worker failing is a warning");
	assert_eq!(
		restarts_of(&fake, "proj-api-1").len(),
		1,
		"{:?}",
		writes(&fake)
	);
	let log = String::from_utf8(logs.lock().unwrap().clone()).unwrap();
	assert!(
		log.contains("optional service worker did not start"),
		"{log}"
	);
}

#[tokio::test]
async fn tolerated_dependency_start_failure_keeps_the_dependent_restart() {
	let logs = Arc::new(Mutex::new(Vec::new()));
	let _guard = tracing::subscriber::set_default(crate::ui::log::capture(logs.clone()));
	tracing::callsite::rebuild_interest_cache();
	let _serial = super::super::LOG_CAPTURE.lock().await;
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(TOLERATED_WEB).expect("parse");
	let hashes = hashes_of(&file, base.path()).await;
	let listing = Listing::new(Mutex::new("[]".to_string()));
	set(
		&listing,
		vec![
			entry("proj-db-1", "db", STALE, "running", false),
			entry("proj-api-1", "api", &hashes["proj-api-1"], "running", false),
		],
	);
	let fake = daemon(listing, &[("proj-web-1", "start refused")], &[], 0);
	engine(&fake, base.path())
		.up(&file)
		.await
		.expect("an optional web failing its start is a warning");
	assert_eq!(
		restarts_of(&fake, "proj-api-1").len(),
		1,
		"{:?}",
		writes(&fake)
	);
	let log = String::from_utf8(logs.lock().unwrap().clone()).unwrap();
	assert!(log.contains("optional service web did not start"), "{log}");
}

/// `web` is a target and `api` is an enabled dependent that declares it optional.
const DB_WEB_API_OPTIONAL: &str = "services:\n  db:\n    image: alpine:latest\n    pull_policy: never\n  web:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      db:\n        condition: service_started\n        restart: true\n  api:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      web:\n        condition: service_started\n        required: false\n";

#[tokio::test]
async fn explicit_target_restart_failure_is_fatal_when_its_dependent_is_optional() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(DB_WEB_API_OPTIONAL).expect("parse");
	let hashes = hashes_of(&file, base.path()).await;
	let listing = Listing::new(Mutex::new("[]".to_string()));
	set(
		&listing,
		vec![
			entry("proj-db-1", "db", STALE, "running", false),
			entry("proj-web-1", "web", &hashes["proj-web-1"], "running", false),
			entry("proj-api-1", "api", &hashes["proj-api-1"], "running", false),
		],
	);
	let fake = daemon(listing, &[], &[("proj-web-1", "restart refused")], 0);
	let targets = ["db".to_string(), "web".to_string()];
	let err = engine(&fake, base.path())
		.up_with_options(&file, false, &[], &targets, false, false, false, false)
		.await
		.expect_err("a named web whose restart is refused fails up");
	assert!(err.to_string().contains("restart refused"), "{err}");
}

/// `db` is replaced; `web` restarts with it and `db`'s post_start hook exits 3.
const DB_HOOK: &str = "services:\n  db:\n    image: alpine:latest\n    pull_policy: never\n    post_start:\n      - command: check\n  web:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      db:\n        condition: service_started\n        restart: true\n";

#[tokio::test]
async fn replacement_is_recorded_before_its_failing_hook() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(DB_HOOK).expect("parse");
	hashes_of(&file, base.path()).await;
	let listing = Listing::new(Mutex::new("[]".to_string()));
	set(
		&listing,
		vec![entry("proj-db-1", "db", STALE, "running", false)],
	);
	let fake = daemon(listing, &[], &[], 3);
	let existing: HashMap<String, ExistingContainer> = HashMap::from([(
		"proj-db-1".to_string(),
		ExistingContainer {
			config_hash: Some(STALE.to_string()),
			image_id: CURRENT.to_string(),
			service: Some("db".to_string()),
			oneoff: false,
			pod_name: String::new(),
			working_dir: None,
		},
	)]);
	let enabled: HashSet<String> = HashSet::from(["db".to_string()]);
	let recorder =
		Mutex::new(crate::engine::lifecycle::up::restart_dependents::ServiceOutcome::default());
	let (outcome, result) = engine(&fake, base.path())
		.up_one_service_recorded(
			"db",
			&file,
			&enabled,
			&None,
			&existing,
			false,
			false,
			true,
			&HashMap::new(),
			&recorder,
		)
		.await;
	assert!(result.is_err(), "the hook exits 3: {result:?}");
	assert!(outcome.replaced, "{outcome:?}");
	assert!(
		recorder.lock().unwrap().replaced,
		"the replacement is recorded before the hook runs"
	);
}

/// `web` scales to two, its `post_start` hook hangs on the replica it replaces;
/// `other` starts on its own and its start is refused once released. `api` restarts
/// with `web`. Neither `web` nor `other` completes before the refusal.
const WEB_OTHER_API_HOOK: &str = "services:\n  web:\n    image: alpine:latest\n    pull_policy: never\n    scale: 2\n    post_start:\n      - command: check\n  other:\n    image: alpine:latest\n    pull_policy: never\n  api:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      web:\n        condition: service_started\n        restart: true\n";

#[tokio::test(start_paused = true)]
async fn cancelled_service_kept_replica_is_not_a_dependent_restart() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(WEB_OTHER_API_HOOK).expect("parse");
	let first = Local::with(vec![Hook::Clean], "[]", None, None);
	Engine::with_base_dir(first.client(), "proj".into(), base.path().to_path_buf())
		.up(&file)
		.await
		.expect("the first up succeeds");
	let hashes = first.created_hashes();
	drop(first);
	let listing = serde_json::Value::Array(vec![
		entry("proj-web-1", "web", STALE, "running", false),
		entry("proj-web-2", "web", &hashes["proj-web-2"], "running", false),
		entry("proj-api-1", "api", &hashes["proj-api-1"], "running", false),
	])
	.to_string();
	let gate = Arc::new(Notify::new());
	let local = Local::with(
		vec![Hook::Hang],
		&listing,
		None,
		Some(("proj-other-1", gate.clone())),
	);
	let engine = Engine::with_base_dir(local.client(), "proj".into(), base.path().to_path_buf());
	let mut op = pin!(engine.up(&file));
	until_signalled(&local.started(1), &mut op).await;
	gate.notify_one();
	let err = settle(&mut op)
		.await
		.expect_err("other's refused start fails up");
	assert!(err.to_string().contains("start refused"), "{err}");
	assert_eq!(local.count("/proj-api-1/restart"), 1, "api restarts once");
	// web has no dependency on a replaced service: its kept replica is not a
	// dependent of anything that changed, so the cascade leaves it alone.
	assert_eq!(
		local.count("/proj-web-2/restart"),
		0,
		"web-2 is not restarted"
	);
}

/// Drives `operation` to its end, yielding so the daemon's I/O runs.
async fn settle<F: Future>(operation: &mut Pin<&mut F>) -> F::Output {
	let begun = Instant::now();
	loop {
		tokio::select! {
			biased;
			output = operation.as_mut() => return output,
			() = tokio::task::yield_now() => {}
		}
		assert!(
			begun.elapsed() < Duration::from_secs(1),
			"the operation did not end"
		);
	}
}

/// A single `web` whose name `listing` holds with the given one-off flag and service.
fn held_web(holder: &str, oneoff: bool) -> Listing {
	let listing = Listing::new(Mutex::new("[]".to_string()));
	set(
		&listing,
		vec![entry("proj-web-1", holder, "abc", "running", oneoff)],
	);
	listing
}

const WEB_ONLY: &str = "services:\n  web:\n    image: alpine:latest\n    pull_policy: never\n";
const WEB_AND_OTHER: &str = "services:\n  web:\n    image: alpine:latest\n    pull_policy: never\n  other:\n    image: alpine:latest\n    pull_policy: never\n";

#[tokio::test]
async fn name_held_by_a_one_off_container_is_refused() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(WEB_ONLY).expect("parse");
	let fake = daemon(held_web("web", true), &[], &[], 0);
	let err = engine(&fake, base.path())
		.up(&file)
		.await
		.expect_err("a one-off container holds the name");
	assert!(
		err.to_string().contains("held by a one-off run container"),
		"{err}"
	);
	assert!(
		!created_hashes(&fake).contains_key("proj-web-1"),
		"no container is created for web: {:?}",
		writes(&fake)
	);
}

#[tokio::test]
async fn name_held_by_another_service_is_refused() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(WEB_AND_OTHER).expect("parse");
	let fake = daemon(held_web("other", false), &[], &[], 0);
	let err = engine(&fake, base.path())
		.up(&file)
		.await
		.expect_err("another service of the project holds the name");
	assert!(err.to_string().contains("held by service 'other'"), "{err}");
	assert!(
		!created_hashes(&fake).contains_key("proj-web-1"),
		"no container is created for web: {:?}",
		writes(&fake)
	);
}

/// `db` is stale and its replacement's create is refused. `db` is required by `web`,
/// so its failure fails the run and blocks `web` from starting or being created.
/// The new container is created under its staging name first, so a refused create
/// removes nothing: `db`'s old container stays in place and `web-1` stays bound to
/// a running container, and nothing is restarted. Blocking never leaves a live
/// replica on a container this run removed or replaced.
const DB_WEB_RESTART: &str = "services:\n  db:\n    image: alpine:latest\n    pull_policy: never\n  web:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      db:\n        condition: service_started\n        restart: true\n";

#[tokio::test]
async fn refused_replacement_create_leaves_a_live_dependent_alone() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(DB_WEB_RESTART).expect("parse");
	let first = Local::with(vec![], "[]", None, None);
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
	let local = Local::with(vec![], &listing, Some("proj-db-1"), None);
	let err = engine_of(&local, base.path())
		.up(&file)
		.await
		.expect_err("db's refused create fails up");
	assert!(err.to_string().contains("create refused"), "{err}");
	assert_eq!(
		local.count("/proj-web-1/restart"),
		0,
		"db's old container was not removed, so web-1 is not restarted"
	);
	assert!(
		!local.bodied("proj-web"),
		"web is blocked: no web container is created"
	);
}

fn engine_of(local: &Local, base: &std::path::Path) -> Engine {
	Engine::with_base_dir(local.client(), "proj".into(), base.to_path_buf())
}
