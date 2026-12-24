//! Reviewer cases of the `up` restart cascade: explicit targets, the error order
//! of a level, the implicit `network_mode` edge, and the progress rows of a
//! blocked service with two replicas.

use super::super::restart_fixtures::*;
use crate::engine::fake_podman::{self, FakePodman, FakeReply};
use crate::engine::Engine;
use crate::ui::progress::capture::Capture;
use std::sync::{Arc, Mutex};

/// A daemon for `up` and `restart` in which each `(container, message)` pair
/// refuses that container's restart with a 500 carrying `message`. Execs are
/// created as `exec-1`, start cleanly, and exit with `exit`.
fn daemon(
	listing: Listing,
	refusals: &'static [(&'static str, &'static str)],
	exit: i32,
) -> FakePodman {
	fake_podman::start_replying(move |method, target| {
		for (name, message) in refusals {
			if method == "POST" && target.contains(&format!("/containers/{name}/restart")) {
				return FakeReply::Body(500, format!(r#"{{"message":"{message}"}}"#));
			}
		}
		if method == "POST" && target.contains("/exec/") && target.ends_with("/start") {
			return FakeReply::ChunkedEnd(Vec::new());
		}
		if method == "POST" && target.contains("/exec") {
			return FakeReply::Body(200, r#"{"Id":"exec-1"}"#.to_string());
		}
		if method == "GET" && target.contains("/exec/") && target.ends_with("/json") {
			return FakeReply::Body(200, format!(r#"{{"ExitCode":{exit}}}"#));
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
		if method == "GET" {
			return FakeReply::Body(404, r#"{"message":"not found"}"#.to_string());
		}
		FakeReply::Body(200, "{}".to_string())
	})
}

/// The hashes of a first `up` over an empty daemon whose hooks succeed.
async fn first_up_hooks(
	file: &crate::compose::types::ComposeFile,
	base: &std::path::Path,
) -> std::collections::HashMap<String, String> {
	let fake = daemon(Listing::new(Mutex::new("[]".to_string())), &[], 0);
	Engine::with_base_dir(fake.client(), "proj".into(), base.to_path_buf())
		.up_with_options(file, false, &[], &[], false, false, false, false)
		.await
		.expect("the first up must succeed");
	created_hashes(&fake)
}

fn engine(fake: &FakePodman, base: &std::path::Path) -> Engine {
	Engine::with_base_dir(fake.client(), "proj".into(), base.to_path_buf())
}

/// `fpm` is replaced; `web` restarts with it; `api` declares `web` optional. The
/// run names all three services, so `web` is an explicit target.
const FPM_WEB_API: &str = "services:\n  fpm:\n    image: alpine:latest\n    pull_policy: never\n  web:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      fpm:\n        condition: service_started\n        restart: true\n  api:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      web:\n        condition: service_started\n        required: false\n";

#[tokio::test]
async fn explicit_target_restart_failure_fails_up() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(FPM_WEB_API).expect("parse");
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
	let fake = daemon(listing, &[("proj-web-1", "restart refused")], 0);
	let targets: Vec<String> = ["fpm", "web", "api"]
		.iter()
		.map(|s| s.to_string())
		.collect();

	let err = Engine::with_base_dir(fake.client(), "proj".into(), base.path().to_path_buf())
		.up_with_options(&file, false, &[], &targets, false, false, false, false)
		.await
		.expect_err("a restart of an explicitly requested service fails up");
	assert!(err.to_string().contains("restart refused"), "{err}");
}

/// `web` is `api`'s dependency and `db`'s dependent; both restart with `db`.
/// `web` has a `post_start` hook that exits 3 on the replica it creates.
const WEB_SCALED_HOOK: &str = "services:\n  db:\n    image: alpine:latest\n    pull_policy: never\n  web:\n    image: alpine:latest\n    pull_policy: never\n    scale: 2\n    post_start:\n      - command: check\n    depends_on:\n      db:\n        condition: service_started\n        restart: true\n  api:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      web:\n        condition: service_started\n        required: false\n";

#[tokio::test]
async fn replica_created_then_failed_post_start_is_not_restarted() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(WEB_SCALED_HOOK).expect("parse");
	let hashes = first_up_hooks(&file, base.path()).await;
	let listing = Listing::new(Mutex::new("[]".to_string()));
	set(
		&listing,
		vec![
			entry("proj-db-1", "db", STALE, "running", false),
			entry("proj-web-1", "web", &hashes["proj-web-1"], "running", false),
		],
	);
	// web-2 is created in this run; its post_start exits 3.
	let fake = daemon(listing, &[], 3);

	engine(&fake, base.path())
		.up(&file)
		.await
		.expect("an optional web failing its hook is a warning");
	assert_eq!(
		restarts_of(&fake, "proj-web-1").len(),
		1,
		"{:?}",
		writes(&fake)
	);
	assert!(
		restarts_of(&fake, "proj-web-2").is_empty(),
		"the replica created in this run already sees db: {:?}",
		writes(&fake)
	);
}

/// `db` is replaced; `web` and `worker` both restart with it, in the same level.
const SIBLINGS: &str = "services:\n  db:\n    image: alpine:latest\n    pull_policy: never\n  web:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      db:\n        condition: service_started\n        restart: true\n  worker:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      db:\n        condition: service_started\n        restart: true\n";

#[tokio::test]
async fn cascade_error_is_the_first_in_level_order() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(SIBLINGS).expect("parse");
	let hashes = first_up(&file, base.path()).await;
	let listing = Listing::new(Mutex::new("[]".to_string()));
	set(
		&listing,
		vec![
			entry("proj-db-1", "db", STALE, "running", false),
			entry("proj-web-1", "web", &hashes["proj-web-1"], "running", false),
			entry(
				"proj-worker-1",
				"worker",
				&hashes["proj-worker-1"],
				"running",
				false,
			),
		],
	);
	let fake = daemon(
		listing,
		&[
			("proj-web-1", "web refused"),
			("proj-worker-1", "worker refused"),
		],
		0,
	);

	let err = engine(&fake, base.path())
		.up(&file)
		.await
		.expect_err("both restarts are refused");
	assert!(err.to_string().contains("web refused"), "{err}");
	assert!(!err.to_string().contains("worker refused"), "{err}");
}

/// `end` reaches `web` only through `network_mode: "service:web"`, which is an
/// implicit dependency edge, and restarts with `db`.
const NETWORK_EDGE: &str = "services:\n  db:\n    image: alpine:latest\n    pull_policy: never\n  web:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      db:\n        condition: service_started\n        restart: true\n  end:\n    image: alpine:latest\n    pull_policy: never\n    network_mode: \"service:web\"\n    pre_stop:\n      - command: stop\n    depends_on:\n      db:\n        condition: service_started\n        restart: true\n";

#[tokio::test]
async fn implicit_network_mode_edge_blocks_downstream() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(NETWORK_EDGE).expect("parse");
	let hashes = first_up(&file, base.path()).await;
	let listing = Listing::new(Mutex::new("[]".to_string()));
	set(
		&listing,
		vec![
			entry("proj-db-1", "db", STALE, "running", false),
			entry("proj-web-1", "web", &hashes["proj-web-1"], "running", false),
			entry("proj-end-1", "end", &hashes["proj-end-1"], "running", false),
		],
	);
	let capture = Capture::start();
	let fake = daemon(listing, &[("proj-web-1", "restart refused")], 0);

	engine(&fake, base.path())
		.up(&file)
		.await
		.expect_err("web's refusal is required: end shares its network");
	assert!(
		restarts_of(&fake, "proj-end-1").is_empty(),
		"{:?}",
		writes(&fake)
	);
	assert!(
		!writes(&fake).iter().any(|r| r.contains("/proj-end-1/exec")),
		"a skipped end runs no hook: {:?}",
		writes(&fake)
	);
	assert!(
		capture
			.verbs()
			.iter()
			.any(|(_, name, verb)| name == "proj-end-1" && verb == "Skipped"),
		"end's row closes as Skipped"
	);
}

/// `db` is replaced; `web` (two replicas) is required by `api` (two replicas),
/// and both restart with `db`.
const TWO_REPLICAS: &str = "services:\n  db:\n    image: alpine:latest\n    pull_policy: never\n  web:\n    image: alpine:latest\n    pull_policy: never\n    scale: 2\n    depends_on:\n      db:\n        condition: service_started\n        restart: true\n  api:\n    image: alpine:latest\n    pull_policy: never\n    scale: 2\n    pre_stop:\n      - command: stop\n    depends_on:\n      db:\n        condition: service_started\n        restart: true\n      web:\n        condition: service_started\n";

#[tokio::test]
async fn blocked_service_with_two_replicas_closes_both_rows() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(TWO_REPLICAS).expect("parse");
	let hashes = first_up(&file, base.path()).await;
	let listing = Listing::new(Mutex::new("[]".to_string()));
	set(
		&listing,
		vec![
			entry("proj-db-1", "db", STALE, "running", false),
			entry("proj-web-1", "web", &hashes["proj-web-1"], "running", false),
			entry("proj-web-2", "web", &hashes["proj-web-2"], "running", false),
			entry("proj-api-1", "api", &hashes["proj-api-1"], "running", false),
			entry("proj-api-2", "api", &hashes["proj-api-2"], "running", false),
		],
	);
	let capture = Capture::start();
	let fake = daemon(
		listing,
		&[
			("proj-web-1", "restart refused"),
			("proj-web-2", "restart refused"),
		],
		0,
	);

	engine(&fake, base.path())
		.up(&file)
		.await
		.expect_err("web's refusals are required");
	for replica in ["proj-api-1", "proj-api-2"] {
		assert!(
			restarts_of(&fake, replica).is_empty(),
			"{replica}: {:?}",
			writes(&fake)
		);
		assert!(
			capture
				.verbs()
				.iter()
				.any(|(_, name, verb)| name == replica && verb == "Skipped"),
			"{replica}'s row closes as Skipped"
		);
	}
}

/// `fpm` stale, so `web` restarts with it; the other services run as `first_up`
/// gave them.
fn fpm_stale(hashes: &std::collections::HashMap<String, String>) -> Listing {
	let listing = Listing::new(Mutex::new("[]".to_string()));
	set(
		&listing,
		vec![
			entry("proj-fpm-1", "fpm", STALE, "running", false),
			entry("proj-web-1", "web", &hashes["proj-web-1"], "running", false),
			entry("proj-api-1", "api", &hashes["proj-api-1"], "running", false),
		],
	);
	listing
}

#[tokio::test]
async fn named_service_alone_fails_up_on_refused_restart() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(FPM_WEB_API).expect("parse");
	let hashes = first_up(&file, base.path()).await;
	let fake = daemon(fpm_stale(&hashes), &[("proj-web-1", "restart refused")], 0);
	let err = Engine::with_base_dir(fake.client(), "proj".into(), base.path().to_path_buf())
		.up_with_options(
			&file,
			false,
			&[],
			&["web".to_string()],
			false,
			false,
			false,
			false,
		)
		.await
		.expect_err("a named web whose restart is refused fails up");
	assert!(err.to_string().contains("restart refused"), "{err}");
}

#[tokio::test]
async fn named_service_and_named_dependent_fail_up_on_refused_restart() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(FPM_WEB_API).expect("parse");
	let hashes = first_up(&file, base.path()).await;
	let fake = daemon(fpm_stale(&hashes), &[("proj-web-1", "restart refused")], 0);
	let targets = ["web".to_string(), "api".to_string()];
	let err = Engine::with_base_dir(fake.client(), "proj".into(), base.path().to_path_buf())
		.up_with_options(&file, false, &[], &targets, false, false, false, false)
		.await
		.expect_err("a named web whose restart is refused fails up, even with api named");
	assert!(err.to_string().contains("restart refused"), "{err}");
}

#[tokio::test]
async fn unnamed_optional_dependency_is_still_tolerated() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(FPM_WEB_API).expect("parse");
	let hashes = first_up(&file, base.path()).await;
	let logs = Arc::new(Mutex::new(Vec::new()));
	let _guard = tracing::subscriber::set_default(crate::ui::log::capture(logs.clone()));
	tracing::callsite::rebuild_interest_cache();
	let _serial = super::super::LOG_CAPTURE.lock().await;
	let fake = daemon(fpm_stale(&hashes), &[("proj-web-1", "restart refused")], 0);
	let targets = ["fpm".to_string(), "api".to_string()];
	Engine::with_base_dir(fake.client(), "proj".into(), base.path().to_path_buf())
		.up_with_options(&file, false, &[], &targets, false, false, false, false)
		.await
		.expect("web is not named, so its optional failure is a warning");
	let text = String::from_utf8(logs.lock().unwrap().clone()).unwrap();
	assert!(
		text.contains("optional service web did not restart"),
		"{text}"
	);
}

#[tokio::test]
async fn up_without_names_keeps_the_tolerated_policy() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(FPM_WEB_API).expect("parse");
	let hashes = first_up(&file, base.path()).await;
	let logs = Arc::new(Mutex::new(Vec::new()));
	let _guard = tracing::subscriber::set_default(crate::ui::log::capture(logs.clone()));
	tracing::callsite::rebuild_interest_cache();
	let _serial = super::super::LOG_CAPTURE.lock().await;
	let fake = daemon(fpm_stale(&hashes), &[("proj-web-1", "restart refused")], 0);
	// No names: every enabled service is in scope, as before the explicit-target rule.
	engine(&fake, base.path())
		.up(&file)
		.await
		.expect("with no names, web's optional failure is a warning");
	let text = String::from_utf8(logs.lock().unwrap().clone()).unwrap();
	assert!(
		text.contains("optional service web did not restart"),
		"{text}"
	);
}

/// `db` is named on the command line and replaced; `web` restarts with it and
/// `api` declares `web` optional. `api` is enabled but outside the target list,
/// so it is not started: the cascade still reads the project's opinion, and the
/// refused restart of `web` is a warning.
const DB_WEB_API: &str = "services:\n  db:\n    image: alpine:latest\n    pull_policy: never\n  web:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      db:\n        condition: service_started\n        restart: true\n  api:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      web:\n        condition: service_started\n        required: false\n";

#[tokio::test]
async fn a_dependent_outside_the_target_list_decides_the_cascade_optionality() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(DB_WEB_API).expect("parse");
	let hashes = first_up_hooks(&file, base.path()).await;
	let listing = Listing::new(Mutex::new("[]".to_string()));
	set(
		&listing,
		vec![
			entry("proj-db-1", "db", STALE, "running", false),
			entry("proj-web-1", "web", &hashes["proj-web-1"], "running", false),
			entry("proj-api-1", "api", &hashes["proj-api-1"], "running", false),
		],
	);
	let logs = Arc::new(Mutex::new(Vec::new()));
	let _guard = tracing::subscriber::set_default(crate::ui::log::capture(logs.clone()));
	tracing::callsite::rebuild_interest_cache();
	let _serial = super::super::LOG_CAPTURE.lock().await;
	let fake = daemon(listing, &[("proj-web-1", "restart refused")], 0);

	engine(&fake, base.path())
		.up_with_options(
			&file,
			false,
			&[],
			&["db".to_string()],
			false,
			false,
			false,
			false,
		)
		.await
		.expect("web is optional for the project, so its refused restart warns");
	let text = String::from_utf8(logs.lock().unwrap().clone()).unwrap();
	assert!(
		text.contains("optional service web did not restart"),
		"{text}"
	);
}
