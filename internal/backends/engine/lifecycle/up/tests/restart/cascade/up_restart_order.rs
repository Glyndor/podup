//! The `up` cascade in order and in sight: dependents restart in dependency
//! order, the restarts are closed as dependency restarts, a one-off beside a
//! regular replica is left alone, and a cascade whose listing fails fails `up`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use super::super::restart_fixtures::*;
use crate::engine::fake_podman;
use crate::engine::Engine;
use crate::error::ComposeError;
use crate::ui::progress::capture::Capture;

const WEB_AND_API: &str = "services:\n  fpm:\n    image: alpine:latest\n    pull_policy: never\n  web:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      fpm:\n        condition: service_started\n        restart: true\n  api:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      fpm:\n        condition: service_started\n        restart: true\n      web:\n        condition: service_started\n        restart: true\n";

#[tokio::test]
async fn a_replaced_dependency_restarts_web_before_api() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(WEB_AND_API).expect("parse");
	let hashes = first_up(&file, base.path()).await;
	let listing = Listing::new(Mutex::new("[]".to_string()));
	set(
		&listing,
		vec![
			entry("proj-fpm-1", "fpm", STALE, "running", false),
			entry("proj-web-1", "web", &hashes["proj-web-1"], "running", false),
			entry("proj-api-1", "api", &hashes["proj-api-1"], "running", false),
		],
	);
	let fake = host(listing);

	Engine::with_base_dir(fake.client(), "proj".into(), base.path().to_path_buf())
		.up(&file)
		.await
		.expect("up must succeed");

	let sent = writes(&fake);
	let web = sent
		.iter()
		.position(|r| r.contains("/containers/proj-web-1/restart"))
		.expect("web is restarted");
	let api = sent
		.iter()
		.position(|r| r.contains("/containers/proj-api-1/restart"))
		.expect("api is restarted");
	assert!(
		web < api,
		"web (a level before api) restarts first: {sent:?}"
	);
}

/// The cascade's rows close as dependency restarts on the up board: the
/// flushed kept row is not the only record of the restarted container.
#[tokio::test]
async fn the_cascade_restarts_close_as_dependency_restarts() {
	let base = tempfile::tempdir().expect("tempdir");
	let hashes = first_up(&compose(), base.path()).await;
	let listing = Listing::new(Mutex::new("[]".to_string()));
	set(&listing, fpm_replaced_web(&hashes, None, None));
	let fake = host(listing);
	let capture = Capture::start();

	Engine::with_base_dir(fake.client(), "proj".into(), base.path().to_path_buf())
		.up(&compose())
		.await
		.expect("up must succeed");

	let verbs = capture.verbs();
	for container in ["proj-web-1", "proj-web-2"] {
		assert!(
			verbs
				.iter()
				.any(|(_, n, v)| n == container && v == "Restarted (dependency)"),
			"{container} closes as a dependency restart: {verbs:?}"
		);
	}
}

#[tokio::test]
async fn a_one_off_next_to_a_regular_running_replica_leaves_only_the_regular_one_restarted() {
	let base = tempfile::tempdir().expect("tempdir");
	let hashes = first_up(&compose(), base.path()).await;
	let listing = Listing::new(Mutex::new("[]".to_string()));
	set(
		&listing,
		vec![
			entry("proj-fpm-1", "fpm", STALE, "running", false),
			entry("proj-web-1", "web", &hashes["proj-web-1"], "running", false),
			entry(
				"proj-web-run-7",
				"web",
				&hashes["proj-web-1"],
				"running",
				true,
			),
		],
	);
	let fake = host(listing);

	Engine::with_base_dir(fake.client(), "proj".into(), base.path().to_path_buf())
		.up(&compose())
		.await
		.expect("up must succeed");

	let restarts: Vec<String> = writes(&fake)
		.into_iter()
		.filter(|r| r.contains("/restart"))
		.collect();
	assert_eq!(
		restarts.len(),
		1,
		"only the regular web-1 restarts: {restarts:?}"
	);
	assert!(restarts_of(&fake, "proj-web-1").len() == 1);
}

/// The cascade lists the project's containers once more, after the up walk has
/// replaced its dependency. When that listing fails, `up` returns the error: it
/// does not finish as if nothing had to restart.
#[tokio::test]
async fn a_cascade_listing_that_fails_fails_up() {
	let base = tempfile::tempdir().expect("tempdir");
	let hashes = first_up(&compose(), base.path()).await;
	let listing = Listing::new(Mutex::new("[]".to_string()));
	set(&listing, fpm_replaced_web(&hashes, None, None));
	let created = Arc::new(AtomicBool::new(false));
	let seen_create = created.clone();
	let fake = fake_podman::start(move |method, target| {
		if method == "POST" && target.contains("/containers/create") {
			seen_create.store(true, Ordering::SeqCst);
		}
		if let Some((status, body)) = listed_inspect(&listing, method, target) {
			return (status, body);
		}
		if method == "GET" && target.contains("/containers/json") {
			if seen_create.load(Ordering::SeqCst) {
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

	let result = Engine::with_base_dir(fake.client(), "proj".into(), base.path().to_path_buf())
		.up(&compose())
		.await;

	match result {
		Err(ComposeError::Podman(e)) => {
			assert!(e.is_status(500), "the listing's 500 is returned: {e:?}")
		}
		other => panic!("up must return the listing's error, got {other:?}"),
	}
}

const WEB_WITH_HOOK: &str = "services:\n  fpm:\n    image: alpine:latest\n    pull_policy: never\n  web:\n    image: alpine:latest\n    pull_policy: never\n    pre_stop:\n      - command: sleep 600\n    depends_on:\n      fpm:\n        condition: service_started\n        restart: true\n";
const DB_X_Y: &str = "services:\n  db:\n    image: alpine:latest\n    pull_policy: never\n  x:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      db:\n        condition: service_started\n        restart: true\n  y:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      x:\n        condition: service_started\n        restart: true\n      db:\n        condition: service_started\n        restart: true\n";

/// The cascade's hook never returns: `up` ends at the restart deadline, and the
/// dependent's restart request is sent after the hook is abandoned.
#[tokio::test]
async fn a_dependent_whose_pre_stop_never_returns_ends_up_on_the_deadline() {
	tokio::time::pause();
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(WEB_WITH_HOOK).expect("parse");
	let hashes = first_up(&file, base.path()).await;
	let listing = Listing::new(Mutex::new("[]".to_string()));
	set(
		&listing,
		vec![
			entry("proj-fpm-1", "fpm", STALE, "running", false),
			entry("proj-web-1", "web", &hashes["proj-web-1"], "running", false),
		],
	);
	let fake = fake_podman::hook_never_returns(listing);

	Engine::with_base_dir(fake.client(), "proj".into(), base.path().to_path_buf())
		.up(&file)
		.await
		.expect("up completes at the restart deadline");

	assert_eq!(
		restarts_of(&fake, "proj-web-1").len(),
		1,
		"web-1 is restarted once: {:?}",
		writes(&fake)
	);
}

/// A kept dependent whose order is one level below another dependent restarts
/// first: `y` depends on `x`, which depends on the replaced `db`.
#[tokio::test]
async fn a_cascade_across_two_levels_restarts_x_before_y() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(DB_X_Y).expect("parse");
	let hashes = first_up(&file, base.path()).await;
	let listing = Listing::new(Mutex::new("[]".to_string()));
	set(
		&listing,
		vec![
			entry("proj-db-1", "db", STALE, "running", false),
			entry("proj-x-1", "x", &hashes["proj-x-1"], "running", false),
			entry("proj-y-1", "y", &hashes["proj-y-1"], "running", false),
		],
	);
	let fake = host(listing);

	Engine::with_base_dir(fake.client(), "proj".into(), base.path().to_path_buf())
		.up(&file)
		.await
		.expect("up must succeed");

	let sent = writes(&fake);
	let x = sent
		.iter()
		.position(|r| r.contains("/containers/proj-x-1/restart"))
		.expect("x restarts");
	let y = sent
		.iter()
		.position(|r| r.contains("/containers/proj-y-1/restart"))
		.expect("y restarts");
	assert!(x < y, "x (level 1) restarts before y (level 2): {sent:?}");
}

/// A dependent that was stopped before the run is started by `up` (it is kept,
/// and started again), so it is running at the cascade and restarts exactly once.
#[tokio::test]
async fn a_stopped_dependent_that_up_starts_is_restarted_once() {
	let base = tempfile::tempdir().expect("tempdir");
	let hashes = first_up(&compose(), base.path()).await;
	let web_hash = hashes["proj-web-1"].clone();
	let listing = Listing::new(Mutex::new("[]".to_string()));
	set(
		&listing,
		vec![
			entry("proj-fpm-1", "fpm", STALE, "running", false),
			entry("proj-web-1", "web", &web_hash, "exited", false),
		],
	);
	let flip = listing.clone();
	let fake = fake_podman::start(move |method, target| {
		if method == "POST" && target.contains("/containers/proj-web-1/start") {
			set(
				&flip,
				vec![
					entry("proj-fpm-1", "fpm", STALE, "running", false),
					entry("proj-web-1", "web", &web_hash, "running", false),
				],
			);
		}
		if let Some((status, body)) = listed_inspect(&listing, method, target) {
			return (status, body);
		}
		if method == "GET" && target.contains("/containers/json") {
			return (200, flip.lock().unwrap().clone());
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

	Engine::with_base_dir(fake.client(), "proj".into(), base.path().to_path_buf())
		.up(&compose())
		.await
		.expect("up must succeed");

	assert_eq!(
		restarts_of(&fake, "proj-web-1").len(),
		1,
		"web-1 restarts exactly once: {:?}",
		writes(&fake)
	);
}
