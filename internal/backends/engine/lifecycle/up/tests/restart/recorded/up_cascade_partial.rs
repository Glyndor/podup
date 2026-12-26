//! A service whose future a sibling's failure drops still counts as a cause when
//! its removal was issued: the failed run restarts the live replicas of its
//! dependents that were there before the run, and nothing the run created.

use super::super::cascade::up_failed_start_pins::{daemon, hashes_of};
use super::super::post_start_daemon::{until_signalled, Hook, Local};
use super::super::restart_fixtures::*;
use super::super::restart_fixtures::{Rejection, Reply};
use super::up_failed_dependent_kept::FPM_WEB;
use crate::engine::lifecycle::ExistingContainer;
use crate::engine::Engine;
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::path::Path;
use std::pin::{pin, Pin};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::Notify;

/// `web` has two replicas and restarts with `db`; its `post_start` hook runs on
/// the replica it replaces; `third`'s start is refused once released.
const COMPOSE_CANCELLED: &str = "services:\n  db:\n    image: alpine:latest\n    pull_policy: never\n  web:\n    image: alpine:latest\n    pull_policy: never\n    scale: 2\n    post_start:\n      - command: check\n    depends_on:\n      db:\n        condition: service_started\n        restart: true\n  third:\n    image: alpine:latest\n    pull_policy: never\n";

/// `other` starts after `db` and its hook hangs; `web` waits for `other`; `third`
/// fails once released. `web` is dropped before it touches any replica.
const COMPOSE_UNTOUCHED: &str = "services:\n  db:\n    image: alpine:latest\n    pull_policy: never\n  other:\n    image: alpine:latest\n    pull_policy: never\n    post_start:\n      - command: check\n    depends_on:\n      db:\n        condition: service_started\n  web:\n    image: alpine:latest\n    pull_policy: never\n    scale: 2\n    depends_on:\n      db:\n        condition: service_started\n        restart: true\n      other:\n        condition: service_started\n  third:\n    image: alpine:latest\n    pull_policy: never\n";

/// `web` has two replicas and restarts with `db`; `worker` starts after `web`.
const COMPOSE_COMPLETE: &str = "services:\n  db:\n    image: alpine:latest\n    pull_policy: never\n  web:\n    image: alpine:latest\n    pull_policy: never\n    scale: 2\n    depends_on:\n      db:\n        condition: service_started\n        restart: true\n  worker:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      web:\n        condition: service_started\n";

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

/// The hashes of the first `up` of `yaml`, read from a daemon whose hooks succeed.
async fn first_hashes(yaml: &str, base: &Path) -> HashMap<String, String> {
	let file = crate::parse_str(yaml).expect("parse");
	let first = Local::with(vec![Hook::Clean], "[]", None, None);
	Engine::with_base_dir(first.client(), "proj".into(), base.to_path_buf())
		.up(&file)
		.await
		.expect("the first up succeeds");
	first.created_hashes()
}

/// `web-1` or `web-2` is stale (replaced when `up` runs); the other is current.
/// The daemon's hook runs on the replaced replica; the lookup a current replica
/// makes (its image) is held, so that replica never gets past its check; `third`
/// fails once the replaced replica's hook has begun. Returns the daemon and the
/// error `up` returned.
async fn cancelled_run(base: &Path, stale_web: &str) -> (Local, String) {
	let file = crate::parse_str(COMPOSE_CANCELLED).expect("parse");
	let hashes = first_hashes(COMPOSE_CANCELLED, base).await;
	let web_hash = |name: &str| {
		if name == stale_web {
			STALE.to_string()
		} else {
			hashes[name].clone()
		}
	};
	let listing = serde_json::Value::Array(vec![
		entry("proj-db-1", "db", STALE, "running", false),
		entry(
			"proj-web-1",
			"web",
			&web_hash("proj-web-1"),
			"running",
			false,
		),
		entry(
			"proj-web-2",
			"web",
			&web_hash("proj-web-2"),
			"running",
			false,
		),
	])
	.to_string();
	let refuse = Arc::new(Notify::new());
	let held = Arc::new(Notify::new());
	let local = Local::with_hold(
		vec![Hook::Hang],
		&listing,
		None,
		Some(("proj-third-1", refuse.clone())),
		Some(("/images/", held)),
	);
	let engine = Engine::with_base_dir(local.client(), "proj".into(), base.to_path_buf());
	let mut op = pin!(engine.up(&file));
	until_signalled(&local.started(1), &mut op).await;
	refuse.notify_one();
	let err = settle(&mut op)
		.await
		.expect_err("third's refused start fails up");
	(local, err.to_string())
}

#[tokio::test(start_paused = true)]
async fn cancelled_web_replica_not_reached_is_restarted() {
	let base = tempfile::tempdir().expect("tempdir");
	let (local, err) = cancelled_run(base.path(), "proj-web-1").await;
	assert!(err.contains("start refused"), "{err}");
	assert_eq!(
		local.count("/containers/proj-web-2/restart"),
		1,
		"web-2 was left alone and its dependency was replaced: restarted once"
	);
	assert_eq!(
		local.count("/containers/proj-web-1/restart"),
		0,
		"web-1 was replaced in this run and already sees the new db"
	);
}

#[tokio::test(start_paused = true)]
async fn cancelled_kept_replica_of_a_replaced_dependency_is_restarted() {
	let base = tempfile::tempdir().expect("tempdir");
	let (local, err) = cancelled_run(base.path(), "proj-web-2").await;
	assert!(err.contains("start refused"), "{err}");
	assert_eq!(
		local.count("/containers/proj-web-1/restart"),
		1,
		"web-1 still points at the replaced db: restarted once"
	);
	assert_eq!(
		local.count("/containers/proj-web-2/restart"),
		0,
		"web-2 was replaced in this run"
	);
}

#[tokio::test]
async fn complete_service_keeps_its_kept_replica_restart() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(COMPOSE_COMPLETE).expect("parse");
	let hashes = hashes_of(&file, base.path()).await;
	let listing = Listing::new(Mutex::new("[]".to_string()));
	set(
		&listing,
		vec![
			entry("proj-db-1", "db", STALE, "running", false),
			entry("proj-web-1", "web", STALE, "running", false),
			entry("proj-web-2", "web", &hashes["proj-web-2"], "running", false),
		],
	);
	let fake = daemon(listing, &[("proj-worker-1", "start refused")], &[], 0);
	let err = Engine::with_base_dir(fake.client(), "proj".into(), base.path().to_path_buf())
		.up(&file)
		.await
		.expect_err("worker's refused start fails up");
	assert!(err.to_string().contains("start refused"), "{err}");
	assert_eq!(
		restarts_of(&fake, "proj-web-2").len(),
		1,
		"{:?}",
		writes(&fake)
	);
	assert!(
		restarts_of(&fake, "proj-web-1").is_empty(),
		"{:?}",
		writes(&fake)
	);
}

#[tokio::test(start_paused = true)]
async fn service_dropped_before_any_replica_restarts_every_live_replica() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(COMPOSE_UNTOUCHED).expect("parse");
	let hashes = first_hashes(COMPOSE_UNTOUCHED, base.path()).await;
	let listing = serde_json::Value::Array(vec![
		entry("proj-db-1", "db", STALE, "running", false),
		entry("proj-web-1", "web", &hashes["proj-web-1"], "running", false),
		entry("proj-web-2", "web", &hashes["proj-web-2"], "running", false),
	])
	.to_string();
	let refuse = Arc::new(Notify::new());
	let local = Local::with(
		vec![Hook::Hang],
		&listing,
		None,
		Some(("proj-third-1", refuse.clone())),
	);
	let engine = Engine::with_base_dir(local.client(), "proj".into(), base.path().to_path_buf());
	let mut op = pin!(engine.up(&file));
	until_signalled(&local.started(1), &mut op).await;
	refuse.notify_one();
	let err = settle(&mut op)
		.await
		.expect_err("third's refused start fails up");
	assert!(err.to_string().contains("start refused"), "{err}");
	assert_eq!(
		local.count("/containers/proj-web-1/restart"),
		1,
		"web-1 is restarted once"
	);
	assert_eq!(
		local.count("/containers/proj-web-2/restart"),
		1,
		"web-2 is restarted once"
	);
}

/// `web` has one stale replica and `api` restarts with it; `third` is independent.
const COMPOSE_REMOVED: &str = "services:\n  web:\n    image: alpine:latest\n    pull_policy: never\n  api:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      web:\n        condition: service_started\n        restart: true\n  third:\n    image: alpine:latest\n    pull_policy: never\n";

/// Drives `operation` until the daemon has read a request containing `needle`.
async fn until_read<F>(local: &Local, needle: &str, operation: &mut Pin<&mut F>)
where
	F: Future,
	F::Output: std::fmt::Debug,
{
	let begun = Instant::now();
	while local.count(needle) == 0 {
		tokio::select! {
			biased;
			result = operation.as_mut() => panic!("the operation ended first: {result:?}"),
			() = tokio::task::yield_now() => {}
		}
		assert!(
			begun.elapsed() < Duration::from_secs(1),
			"no request arrived: {needle}"
		);
	}
}

#[tokio::test(start_paused = true)]
async fn a_replacement_create_cancelled_before_it_lands_removes_nothing() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(COMPOSE_REMOVED).expect("parse");
	let hashes = first_hashes(COMPOSE_REMOVED, base.path()).await;
	let listing = serde_json::Value::Array(vec![
		entry("proj-web-1", "web", STALE, "running", false),
		entry("proj-api-1", "api", &hashes["proj-api-1"], "running", false),
	])
	.to_string();
	// web's replacement is created under its staging name, and that create is held
	// for good. Nothing has been removed yet, so when third's start is refused and
	// the run is cancelled, web's old container is still there and api is not
	// restarted.
	let refuse = Arc::new(Notify::new());
	let held = Arc::new(Notify::new());
	let local = Local::with_hold_create(
		vec![],
		&listing,
		Some(("proj-third-1", refuse.clone())),
		("proj-web-1", held),
	);
	let engine = Engine::with_base_dir(local.client(), "proj".into(), base.path().to_path_buf());
	let mut op = pin!(engine.up(&file));
	until_read(&local, "/containers/create", &mut op).await;
	refuse.notify_one();
	let err = settle(&mut op)
		.await
		.expect_err("third's refused start fails up");
	assert!(err.to_string().contains("start refused"), "{err}");
	assert_eq!(
		local.count("/containers/proj-web-1?force=true"),
		0,
		"the old container is removed only once its replacement exists"
	);
	assert_eq!(
		local.count("/containers/proj-api-1/restart"),
		0,
		"web's old container is still there, so api is not restarted"
	);
}

#[tokio::test]
async fn rerun_after_a_cancelled_removal_keeps_api_as_it_is() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(COMPOSE_REMOVED).expect("parse");
	let hashes = first_hashes(COMPOSE_REMOVED, base.path()).await;
	// The failed run removed web's old container; nothing of web is left.
	let listing = serde_json::Value::Array(vec![entry(
		"proj-api-1",
		"api",
		&hashes["proj-api-1"],
		"running",
		false,
	)])
	.to_string();
	let local = Local::with(vec![], &listing, None, None);
	Engine::with_base_dir(local.client(), "proj".into(), base.path().to_path_buf())
		.up(&file)
		.await
		.expect("the rerun with the sibling fixed succeeds");
	assert!(
		local.bodied("proj-web-1"),
		"web is created, there is no old one any more"
	);
	// web is only created, not replaced, so it is no cause and api is kept.
	assert_eq!(
		local.count("/containers/proj-api-1/restart"),
		0,
		"api is kept on the rerun: pinned as the code does it today"
	);
}

#[tokio::test(start_paused = true)]
async fn removal_issued_then_dropped_is_a_cause() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(COMPOSE_REMOVED).expect("parse");
	let hashes = first_hashes(COMPOSE_REMOVED, base.path()).await;
	let listing = serde_json::Value::Array(vec![
		entry("proj-web-1", "web", STALE, "running", false),
		entry("proj-api-1", "api", &hashes["proj-api-1"], "running", false),
	])
	.to_string();
	// web's delete is issued and its answer is held; third's start is refused once the
	// delete has been issued. web's future is dropped with the removal issued but not answered.
	let refuse = Arc::new(Notify::new());
	let held = Arc::new(Notify::new());
	let local = Local::with_all(
		vec![],
		&listing,
		None,
		Some(("proj-third-1", refuse.clone())),
		Some(("/containers/proj-web-1?force=true", held)),
		None,
		None,
	);
	let engine = Engine::with_base_dir(local.client(), "proj".into(), base.path().to_path_buf());
	let mut op = pin!(engine.up(&file));
	until_read(&local, "/containers/proj-web-1?force=true", &mut op).await;
	refuse.notify_one();
	let err = settle(&mut op)
		.await
		.expect_err("third's refused start fails up");
	assert!(err.to_string().contains("start refused"), "{err}");
	assert_eq!(
		local.count("/containers/proj-api-1/restart"),
		1,
		"the removal was issued before web's future was dropped: api is restarted once"
	);
}

#[tokio::test(start_paused = true)]
async fn replaced_service_whose_create_completes_is_one_cause() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(COMPOSE_REMOVED).expect("parse");
	let hashes = first_hashes(COMPOSE_REMOVED, base.path()).await;
	let listing =
		serde_json::Value::Array(vec![entry("proj-web-1", "web", STALE, "running", false)])
			.to_string();
	let local = Local::with(vec![], &listing, None, None);
	let engine = Engine::with_base_dir(local.client(), "proj".into(), base.path().to_path_buf());
	let existing: HashMap<String, ExistingContainer> = HashMap::from([(
		"proj-web-1".to_string(),
		ExistingContainer {
			config_hash: Some(STALE.to_string()),
			image_id: CURRENT.to_string(),
			service: Some("web".to_string()),
			oneoff: false,
			pod_name: String::new(),
			working_dir: None,
		},
	)]);
	let enabled: HashSet<String> = HashSet::from(["web".to_string()]);
	let recorder =
		Mutex::new(crate::engine::lifecycle::up::restart_dependents::ServiceOutcome::default());
	let readiness = HashMap::new();
	let mut op = pin!(engine.up_one_service_recorded(
		"web", &file, &enabled, &None, &existing, false, false, true, &readiness, &recorder,
	));
	let (_outcome, result) = settle(&mut op).await;
	result.expect("the replaced web starts");
	let outcome = recorder.lock().unwrap().clone();
	assert!(outcome.replaced, "{outcome:?}");
	let _ = hashes;
}

/// `third` is independent of `fpm`, so its start is not held back by the removal.
const FPM_WEB_LOOSE: &str = "services:\n  fpm:\n    image: alpine:latest\n    pull_policy: never\n  web:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      fpm:\n        condition: service_started\n        restart: true\n  third:\n    image: alpine:latest\n    pull_policy: never\n";

/// `fpm` is replaced, and its old container's DELETE is applied by the daemon while the
/// answer is held open. A sibling's start is refused once the DELETE is in flight, so
/// the run fails and drops `fpm`'s future with its request unanswered. `fpm` is a
/// cause all the same (its removal was issued), so `web-1`, live on an id of the first
/// listing, is restarted once.
#[tokio::test]
async fn a_held_removal_dropped_by_a_failing_sibling_still_makes_its_cause() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(FPM_WEB_LOOSE).expect("parse");
	let hashes = first_hashes(FPM_WEB_LOOSE, base.path()).await;
	let listing = serde_json::Value::Array(vec![
		entry("proj-fpm-1", "fpm", STALE, "running", false),
		entry("proj-web-1", "web", &hashes["proj-web-1"], "running", false),
	])
	.to_string();
	let gate = Arc::new(Notify::new());
	let local = Local::with_rejections_gated(
		vec![],
		&listing,
		vec![Rejection::new(
			"DELETE",
			"/containers/proj-fpm-1",
			"",
			Reply::Held,
			true,
		)],
		Some(("proj-third-1", gate.clone())),
	);
	let engine = Engine::with_base_dir(local.client(), "proj".into(), base.path().to_path_buf());
	let mut op = pin!(engine.up(&file));
	until_read(&local, "DELETE", &mut op).await;
	gate.notify_one();
	let err = settle(&mut op)
		.await
		.expect_err("third's refused start fails up");
	assert!(err.to_string().contains("start refused"), "{err}");
	assert_eq!(
		local.count("/containers/proj-web-1/restart"),
		1,
		"fpm's removal was issued, so web-1 is restarted once"
	);
}

/// `fpm` is not in the first listing, but the owner inspect finds a container of the
/// project under its name, as one that appeared after the listing would. The removal
/// goes through the hook although the listing said the name is free, and the create
/// then succeeds: `fpm` is a cause, so `web-1`, live on an id of the first listing, is
/// restarted once.
#[tokio::test]
async fn a_container_that_appears_after_the_first_listing_is_a_cause() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(FPM_WEB).expect("parse");
	let hashes = first_hashes(FPM_WEB, base.path()).await;
	let listing = serde_json::Value::Array(vec![entry(
		"proj-web-1",
		"web",
		&hashes["proj-web-1"],
		"running",
		false,
	)])
	.to_string();
	let owned = r#"{"Config":{"Labels":{"podup.project":"proj"}}}"#;
	let local = Local::with_rejections(
		vec![],
		&listing,
		vec![Rejection::new(
			"GET",
			"/containers/proj-fpm-1/json",
			"",
			Reply::Status(200, owned),
			false,
		)],
	);
	Engine::with_base_dir(local.client(), "proj".into(), base.path().to_path_buf())
		.up(&file)
		.await
		.expect("the run succeeds");
	assert_eq!(
		local.count("/containers/proj-web-1/restart"),
		1,
		"fpm's removal went through the hook, so web-1 is restarted once"
	);
}
