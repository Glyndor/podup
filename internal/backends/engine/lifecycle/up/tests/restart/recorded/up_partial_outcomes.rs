//! The outcome of a service that partly succeeded: a replica that completed
//! (created, replaced or kept) still counts in the cascade when a sibling
//! replica or a `post_start` hook fails, and a required failure still fails
//! `up` with the error it had.

use super::super::hook_fixtures::{hook_host, HookProbe};
use super::super::restart_fixtures::*;
use crate::engine::fake_podman::{self, FakePodman, FakeReply};
use crate::engine::lifecycle::ExistingContainer;
use crate::engine::Engine;
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::{pin, Pin};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long a test waits in real time for the fake and `up` to settle.
const REAL_BOUND: Duration = Duration::from_secs(1);

/// `db` is stale and replaced; `web` has two replicas and restarts when `db`
/// is replaced; `api` declares `web` optional.
const PARTIAL: &str = "services:\n  db:\n    image: alpine:latest\n    pull_policy: never\n  web:\n    image: alpine:latest\n    pull_policy: never\n    scale: 2\n    depends_on:\n      db:\n        condition: service_started\n        restart: true\n  api:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      web:\n        condition: service_started\n        required: false\n";

/// `db` has one `post_start` hook; `web` restarts with `db` and declares it optional.
const HOOKED: &str = "services:\n  db:\n    image: alpine:latest\n    pull_policy: never\n    stop_grace_period: 0s\n    post_start:\n      - command: check\n  web:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      db:\n        condition: service_started\n        restart: true\n        required: false\n";

/// Three replicas of `web`; `api` depends on it as required.
const THREE_WEB: &str = "services:\n  web:\n    image: alpine:latest\n    pull_policy: never\n    scale: 3\n  api:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      web:\n        condition: service_started\n";

/// What the daemon answers to a hook's exec start.
type Start = Box<dyn Fn() -> FakeReply + Send + Sync>;

/// A daemon for `up` with hooks: exec creation returns `exec-1`, a hook's start
/// answers `start`, and its inspection exits with `exit`. `refused_start` is a
/// container whose start is refused with a 500.
fn hooked_host(
	listing: Listing,
	start: Start,
	exit: i32,
	refused_start: Option<&'static str>,
) -> FakePodman {
	fake_podman::start_replying(move |method, target| {
		if let Some(name) = refused_start {
			if method == "POST" && target.contains(&format!("/containers/{name}/start")) {
				return FakeReply::Body(500, r#"{"message":"start refused"}"#.to_string());
			}
		}
		if let Some((status, body)) = listed_inspect(&listing, method, target) {
			return FakeReply::Body(status, body);
		}
		if method == "GET" && target.contains("/containers/json") {
			return FakeReply::Body(200, listing.lock().unwrap().clone());
		}
		if method == "POST" && target.contains("/exec/") && target.ends_with("/start") {
			return start();
		}
		if method == "POST" && target.contains("/exec") {
			return FakeReply::Body(200, r#"{"Id":"exec-1"}"#.to_string());
		}
		if method == "GET" && target.contains("/exec/") && target.ends_with("/json") {
			return FakeReply::Body(200, format!(r#"{{"ExitCode":{exit}}}"#));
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

/// A first `up` whose hooks succeed, returning the hashes it recorded.
async fn first_up_with_hooks(
	file: &crate::compose::types::ComposeFile,
	base: &std::path::Path,
) -> HashMap<String, String> {
	let fake = hooked_host(
		Listing::new(Mutex::new("[]".to_string())),
		Box::new(|| FakeReply::ChunkedEnd(Vec::new())),
		0,
		None,
	);
	Engine::with_base_dir(fake.client(), "proj".into(), base.to_path_buf())
		.up_with_options(file, false, &[], &[], false, false, false, false)
		.await
		.expect("the first up must succeed");
	created_hashes(&fake)
}

/// A daemon whose starts of `proj-web-2` and `proj-web-3` are refused with 500
/// and 503, each with the message the start of that replica carries.
fn refusing_starts(listing: Listing) -> FakePodman {
	fake_podman::start(move |method, target| {
		if method == "POST" && target.contains("/proj-web-2/start") {
			return (500, r#"{"message":"start two refused"}"#.to_string());
		}
		if method == "POST" && target.contains("/proj-web-3/start") {
			return (503, r#"{"message":"start three refused"}"#.to_string());
		}
		if let Some((status, body)) = listed_inspect(&listing, method, target) {
			return (status, body);
		}
		if method == "GET" && target.contains("/containers/json") {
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
	})
}

/// `web-1` as it runs, so `no_recreate` keeps it.
fn web_one_kept(hashes: &HashMap<String, String>) -> HashMap<String, ExistingContainer> {
	HashMap::from([(
		"proj-web-1".to_string(),
		ExistingContainer {
			config_hash: Some(hashes["proj-web-1"].clone()),
			image_id: CURRENT.to_string(),
			service: Some("web".to_string()),
			oneoff: false,
			pod_name: String::new(),
			working_dir: None,
		},
	)])
}

/// The recorded `up_one_service` of `web` over [`refusing_starts`]: the outcome
/// and the result, with `web-1` kept.
async fn recorded_web(
	hashes: &HashMap<String, String>,
	file: &crate::compose::types::ComposeFile,
	base: &std::path::Path,
) -> (
	crate::engine::lifecycle::up::restart_dependents::ServiceOutcome,
	crate::error::Result<()>,
	FakePodman,
) {
	let listing = Listing::new(Mutex::new("[]".to_string()));
	let fake = refusing_starts(listing);
	let enabled: HashSet<String> = HashSet::from(["web".to_string()]);
	let existing = web_one_kept(hashes);
	let (outcome, result) = Engine::with_base_dir(fake.client(), "proj".into(), base.to_path_buf())
		.up_one_service_recorded(
			"web",
			file,
			&enabled,
			&None,
			&existing,
			true,
			false,
			true,
			&HashMap::new(),
			&Mutex::new(
				crate::engine::lifecycle::up::restart_dependents::ServiceOutcome::default(),
			),
		)
		.await;
	(outcome, result, fake)
}

/// Drives `operation` until the hook session is open. It must not end first.
async fn until_started<F>(probe: &HookProbe, operation: &mut Pin<&mut F>)
where
	F: Future,
	F::Output: std::fmt::Debug,
{
	let begun = Instant::now();
	loop {
		tokio::select! {
			biased;
			() = probe.started.notified() => return,
			result = operation.as_mut() => {
				panic!("up ended before the hook started: {result:?}");
			}
			() = tokio::task::yield_now() => {}
		}
		assert!(
			begun.elapsed() < REAL_BOUND,
			"the hook session never opened"
		);
	}
}

/// Drives `operation` to its end, yielding so the fake's I/O runs.
async fn settle<F: Future>(operation: &mut Pin<&mut F>) -> F::Output {
	let begun = Instant::now();
	loop {
		tokio::select! {
			biased;
			output = operation.as_mut() => return output,
			() = tokio::task::yield_now() => {}
		}
		assert!(begun.elapsed() < REAL_BOUND, "up did not end");
	}
}

#[tokio::test]
async fn optional_partial_failure_keeps_restart_candidates() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(PARTIAL).expect("parse");
	let hashes = first_up(&file, base.path()).await;
	let listing = || {
		let listing = Listing::new(Mutex::new("[]".to_string()));
		set(
			&listing,
			vec![
				entry("proj-db-1", "db", STALE, "running", false),
				entry("proj-web-1", "web", &hashes["proj-web-1"], "running", false),
			],
		);
		listing
	};

	// All succeed: the kept web-1 restarts, the created web-2 does not.
	let fake = host(listing());
	Engine::with_base_dir(fake.client(), "proj".into(), base.path().to_path_buf())
		.up(&file)
		.await
		.expect("up must succeed");
	assert_eq!(
		restarts_of(&fake, "proj-web-1").len(),
		1,
		"{:?}",
		writes(&fake)
	);
	assert!(restarts_of(&fake, "proj-web-2").is_empty());

	// web-2's start is refused: web fails as a whole, but web-1 still restarts.
	let logs = Arc::new(Mutex::new(Vec::new()));
	let _guard = tracing::subscriber::set_default(crate::ui::log::capture(logs.clone()));
	// A thread that installs its own capture rebuilds the callsite cache, so a
	// callsite first seen by another test thread still reaches this subscriber.
	tracing::callsite::rebuild_interest_cache();
	let _serial = super::super::LOG_CAPTURE.lock().await;
	let fake = hooked_host(
		listing(),
		Box::new(|| FakeReply::ChunkedEnd(Vec::new())),
		0,
		Some("proj-web-2"),
	);
	Engine::with_base_dir(fake.client(), "proj".into(), base.path().to_path_buf())
		.up(&file)
		.await
		.expect("an optional service failing is a warning");
	assert_eq!(
		restarts_of(&fake, "proj-web-1").len(),
		1,
		"{:?}",
		writes(&fake)
	);
	assert!(restarts_of(&fake, "proj-web-2").is_empty());
	let text = String::from_utf8(logs.lock().unwrap().clone()).unwrap();
	assert!(
		text.contains("optional service web did not start"),
		"{text}"
	);
}

#[tokio::test]
async fn optional_replacement_survives_failed_post_start() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(HOOKED).expect("parse");
	let hashes = first_up_with_hooks(&file, base.path()).await;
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
	// A thread that installs its own capture rebuilds the callsite cache, so a
	// callsite first seen by another test thread still reaches this subscriber.
	tracing::callsite::rebuild_interest_cache();
	let _serial = super::super::LOG_CAPTURE.lock().await;
	// The hook's exec exits with 3 after db was replaced.
	let fake = hooked_host(
		listing,
		Box::new(|| FakeReply::ChunkedEnd(Vec::new())),
		3,
		None,
	);

	Engine::with_base_dir(fake.client(), "proj".into(), base.path().to_path_buf())
		.up(&file)
		.await
		.expect("an optional db failing its hook is a warning");
	assert_eq!(
		restarts_of(&fake, "proj-web-1").len(),
		1,
		"the replaced db is a cause: {:?}",
		writes(&fake)
	);
	let text = String::from_utf8(logs.lock().unwrap().clone()).unwrap();
	assert!(text.contains("optional service db did not start"), "{text}");
	assert!(
		text.contains("lifecycle hook exited with status 3"),
		"{text}"
	);
}

#[tokio::test(start_paused = true)]
async fn optional_replacement_survives_post_start_timeout() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(HOOKED).expect("parse");
	let hashes = first_up_with_hooks(&file, base.path()).await;
	let logs = Arc::new(Mutex::new(Vec::new()));
	let _guard = tracing::subscriber::set_default(crate::ui::log::capture(logs.clone()));
	// A thread that installs its own capture rebuilds the callsite cache, so a
	// callsite first seen by another test thread still reaches this subscriber.
	tracing::callsite::rebuild_interest_cache();
	let _serial = super::super::LOG_CAPTURE.lock().await;
	let listing = Listing::new(Mutex::new("[]".to_string()));
	set(
		&listing,
		vec![
			entry("proj-db-1", "db", STALE, "running", false),
			entry("proj-web-1", "web", &hashes["proj-web-1"], "running", false),
		],
	);
	// db's hook never returns: its grace of zero gives it thirty seconds.
	let probe = HookProbe::new();
	let fake = hook_host(listing, probe.clone(), None);
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), base.path().to_path_buf());
	let mut up = pin!(engine.up(&file));
	until_started(&probe, &mut up).await;
	tokio::time::advance(Duration::from_secs(30)).await;
	settle(&mut up)
		.await
		.expect("an optional db timing out is a warning");

	assert_eq!(
		restarts_of(&fake, "proj-web-1").len(),
		1,
		"the replaced db is a cause: {:?}",
		writes(&fake)
	);
	let text = String::from_utf8(logs.lock().unwrap().clone()).unwrap();
	assert!(
		text.contains("optional service db did not start")
			&& text.contains("lifecycle hook in proj-db-1 did not finish within 30.0s"),
		"{text}"
	);
}

#[tokio::test]
async fn recorded_outcomes_keep_first_replica_error() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(THREE_WEB).expect("parse");
	let hashes = first_up(&file, base.path()).await;

	let (_outcome, result, fake) = recorded_web(&hashes, &file, base.path()).await;
	let err = result.expect_err("replica two's start is refused");
	assert!(err.to_string().contains("start two refused"), "{err}");
	assert!(writes(&fake)
		.iter()
		.any(|r| r.contains("/proj-web-2/start")));
	assert!(writes(&fake)
		.iter()
		.any(|r| r.contains("/proj-web-3/start")));

	// The original wrapper still returns the same first error.
	let existing = web_one_kept(&hashes);
	let enabled: HashSet<String> = HashSet::from(["web".to_string()]);
	let fake = refusing_starts(Listing::new(Mutex::new("[]".to_string())));
	let err = Engine::with_base_dir(fake.client(), "proj".into(), base.path().to_path_buf())
		.up_one_service(
			"web",
			&file,
			&enabled,
			&None,
			&existing,
			true,
			false,
			true,
			&HashMap::new(),
		)
		.await
		.expect_err("the wrapper returns the first error");
	assert!(err.to_string().contains("start two refused"), "{err}");
}

#[tokio::test]
async fn required_startup_error_still_returns_original_error() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(THREE_WEB).expect("parse");
	let hashes = first_up(&file, base.path()).await;

	// The failing service still ends the run with its error.
	let (_outcome, result, _fake) = recorded_web(&hashes, &file, base.path()).await;
	assert!(result.is_err());

	// With web required, `up` fails with the original error and starts no dependent.
	let fake = refusing_starts(Listing::new(Mutex::new("[]".to_string())));
	let err = Engine::with_base_dir(fake.client(), "proj".into(), base.path().to_path_buf())
		.up(&file)
		.await
		.expect_err("a required replica's failure fails up");
	assert!(err.to_string().contains("start two refused"), "{err}");
	assert!(
		!writes(&fake)
			.iter()
			.any(|r| r.contains("/proj-api-1/start")),
		"api must not start: {:?}",
		writes(&fake)
	);
}
