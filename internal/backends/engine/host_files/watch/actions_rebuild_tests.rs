//! A watch rebuild recreates the container the way `up` does.
//!
//! `up` runs the service's `pre_start` steps before the container exists and
//! its `post_start` hooks inside the container once it is up. The rebuild
//! from `watch` created the container on its own, so a service that needs
//! either step came up without it.

use crate::engine::fake_podman;
use crate::engine::Engine;

/// A fake that answers the container and exec round trips a rebuild needs,
/// and records every request in the order it arrived.
fn fake_podman() -> fake_podman::FakePodman {
	fake_podman::start(|method, target| {
		if method == "POST" && target.ends_with("/exec") {
			(200, r#"{"Id":"exec-1"}"#.to_string())
		} else if method == "POST" && target.ends_with("/containers/create") {
			(200, r#"{"Id":"container-1"}"#.to_string())
		} else if method == "POST" && target.ends_with("/start") {
			(200, String::new())
		} else if method == "POST" && target.contains("/wait") {
			(200, "0".to_string())
		} else if method == "GET" && target.contains("/exec/") {
			(200, r#"{"ExitCode":0}"#.to_string())
		} else if method == "DELETE" {
			(200, String::new())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	})
}

const FILE: &str = "services:\n  web:\n    image: alpine:latest\n    pre_start:\n      - command: [\"sh\", \"-c\", \"echo init\"]\n    post_start:\n      - command: [\"sh\", \"-c\", \"echo ready\"]\n";

/// The name of the container every `POST /containers/create` asked for, in
/// the order the requests arrived.
fn created_names(fake: &fake_podman::FakePodman) -> Vec<String> {
	let requests = fake.requests.lock().unwrap().clone();
	let bodies = fake.bodies.lock().unwrap().clone();
	requests
		.iter()
		.enumerate()
		.filter(|(_, r)| r.ends_with("/containers/create"))
		.map(|(i, _)| {
			let spec: serde_json::Value = serde_json::from_slice(&bodies[i]).unwrap_or_default();
			spec.get("name")
				.and_then(|n| n.as_str())
				.unwrap_or_default()
				.to_string()
		})
		.collect()
}

/// The argv of every exec the fake was asked to run.
fn exec_argvs(fake: &fake_podman::FakePodman) -> Vec<Vec<String>> {
	fake.bodies
		.lock()
		.unwrap()
		.iter()
		.filter_map(|body| {
			let value: serde_json::Value = serde_json::from_slice(body).ok()?;
			value
				.get("Cmd")
				.and_then(|cmd| serde_json::from_value(cmd.clone()).ok())
		})
		.collect()
}

/// The rebuild runs the `pre_start` step before the service container
/// exists, and the `post_start` hook inside the container once it is up.
#[tokio::test]
async fn a_watch_rebuild_runs_the_pre_start_step_and_the_post_start_hook() {
	let fake = fake_podman();
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let file = crate::parse_str(FILE).unwrap();

	engine.watch_rebuild(&file, "web").await.unwrap();

	let created = created_names(&fake);
	assert_eq!(
		created.len(),
		2,
		"the pre_start step and the service container must both be created: {created:?}"
	);
	let pre_start = created
		.iter()
		.position(|name| name.contains("pre-start"))
		.unwrap_or_else(|| panic!("the pre_start step container was never created: {created:?}"));
	let service = created
		.iter()
		.position(|name| name == "proj-web-1")
		.unwrap_or_else(|| panic!("the service container was never created: {created:?}"));
	assert!(
		pre_start < service,
		"the pre_start step runs before the service container exists: {created:?}"
	);

	let argvs = exec_argvs(&fake);
	assert!(
		argvs.iter().any(|argv| argv == &["sh", "-c", "echo ready"]),
		"the post_start hook must run inside the container: {argvs:?}"
	);
}

/// A rebuild whose container listing fails still recreates the replica the file
/// declares: the failed listing leaves the names to the file.
#[tokio::test]
async fn a_rebuild_whose_listing_fails_still_recreates_the_declared_replica() {
	let fake = fake_podman::start(|method, target| {
		if method == "GET" && target.contains("/containers/json") {
			(500, r#"{"message":"boom"}"#.to_string())
		} else if method == "POST" && target.ends_with("/containers/create") {
			(200, r#"{"Id":"container-1"}"#.to_string())
		} else if (method == "POST" && target.ends_with("/start")) || method == "DELETE" {
			(200, String::new())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let file = crate::parse_str("services:\n  web:\n    image: alpine:latest\n").unwrap();

	engine.watch_rebuild(&file, "web").await.unwrap();

	let created = created_names(&fake);
	assert!(
		created.iter().any(|name| name == "proj-web-1"),
		"the declared replica was not recreated: {created:?}"
	);
}

/// The `web` service of the project `proj`, as the listing returns it.
fn web_container(name: &str, state: &str) -> String {
	format!(
		r#"{{"Id":"id-{name}","Names":["/{name}"],"State":"{state}","Labels":{{"podup.service":"web","podup.project":"proj","podup.config-hash":"h"}}}}"#
	)
}

/// Three running replicas of `web`, as the listing returns them.
fn three_running() -> String {
	format!(
		"[{},{},{}]",
		web_container("proj-web-1", "running"),
		web_container("proj-web-2", "running"),
		web_container("proj-web-3", "running"),
	)
}

/// A `web` service of three replicas whose `post_start` hook runs in each one.
const PLAIN_FILE: &str = "services:\n  web:\n    image: alpine:latest\n    scale: 3\n    develop:\n      watch:\n        - path: src\n          action: restart\n";

const HOOK_FILE: &str = "services:\n  web:\n    image: alpine:latest\n    scale: 3\n    develop:\n      watch:\n        - path: src\n          action: restart\n    post_start:\n      - command: [\"sh\", \"-c\", \"echo ready\"]\n";

/// A fake whose hook fails inside `proj-web-1` and passes everywhere else.
fn hook_fake(listing: String) -> fake_podman::FakePodman {
	fake_podman::start(move |method, target| {
		if method == "GET" && target.contains("/containers/json") {
			(200, listing.clone())
		} else if method == "POST" && target.ends_with("/containers/proj-web-1/exec") {
			(200, r#"{"Id":"exec-web-1"}"#.to_string())
		} else if method == "POST" && target.ends_with("/exec") {
			(200, r#"{"Id":"exec-1"}"#.to_string())
		} else if method == "GET" && target.contains("/exec/exec-web-1/json") {
			(200, r#"{"ExitCode":1}"#.to_string())
		} else if method == "GET" && target.contains("/exec/") {
			(200, r#"{"ExitCode":0}"#.to_string())
		} else if method == "POST" && target.ends_with("/containers/create") {
			(200, r#"{"Id":"container-1"}"#.to_string())
		} else if (method == "POST" && target.ends_with("/start")) || method == "DELETE" {
			(200, String::new())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	})
}

/// A fake whose first container create succeeds and every later one answers 500.
fn create_fake(listing: String) -> fake_podman::FakePodman {
	let creates = std::sync::atomic::AtomicUsize::new(0);
	fake_podman::start(move |method, target| {
		if method == "GET" && target.contains("/containers/json") {
			(200, listing.clone())
		} else if method == "POST" && target.ends_with("/containers/create") {
			if creates.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
				(200, r#"{"Id":"container-1"}"#.to_string())
			} else {
				(500, r#"{"message":"create refused"}"#.to_string())
			}
		} else if (method == "POST" && target.ends_with("/start")) || method == "DELETE" {
			(200, String::new())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	})
}

/// A `post_start` hook that fails in the first replica stops the rebuild there:
/// that replica is named as failed, and the two after it are named as left.
#[tokio::test]
async fn a_failing_post_start_hook_stops_the_rebuild_and_names_the_replicas_left() {
	let fake = hook_fake(three_running());
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let file = crate::parse_str(HOOK_FILE).unwrap();
	let logs = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
	let _guard = tracing::subscriber::set_default(crate::ui::log::capture(logs.clone()));
	tracing::callsite::rebuild_interest_cache();

	let result = engine.watch_rebuild(&file, "web").await;

	assert!(
		result.is_err(),
		"a failing post_start hook must fail the rebuild"
	);
	let text = String::from_utf8(logs.lock().unwrap().clone()).unwrap();
	assert!(
		text.contains("left with the old image: proj-web-2, proj-web-3"),
		"{text}"
	);
	assert!(
		!text.contains("left with the old image: proj-web-1"),
		"proj-web-1 was not left with the old image: {text}"
	);
	let created = created_names(&fake);
	assert_eq!(
		created,
		["proj-web-1"],
		"only the first replica is recreated: {created:?}"
	);
}

/// A create that fails in the second replica stops the rebuild before the
/// third: the replicas from the failed one on keep the old image.
#[tokio::test]
async fn a_failing_create_stops_the_rebuild_before_the_next_replica() {
	let fake = create_fake(three_running());
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let file = crate::parse_str(PLAIN_FILE).unwrap();
	let logs = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
	let _guard = tracing::subscriber::set_default(crate::ui::log::capture(logs.clone()));
	tracing::callsite::rebuild_interest_cache();

	let result = engine.watch_rebuild(&file, "web").await;

	assert!(result.is_err(), "a refused create must fail the rebuild");
	let text = String::from_utf8(logs.lock().unwrap().clone()).unwrap();
	assert!(
		text.contains("left with the old image: proj-web-2, proj-web-3"),
		"{text}"
	);
	let created = created_names(&fake);
	assert_eq!(
		created,
		["proj-web-1", "proj-web-2"],
		"proj-web-3 must never be created: {created:?} {text}"
	);
}
