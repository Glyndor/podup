//! A watch `restart` of an ordinary service restarts its container and reads
//! nothing back: no inspect and no log read. The settle that follows a restart
//! only looks at generated sidecars.

use std::collections::HashSet;
use std::sync::Arc;

use crate::compose::types::{WatchAction, WatchRule};
use crate::engine::fake_podman;
use crate::engine::Engine;

use super::super::{RuleEntry, RuleShape};

/// A fake that accepts the restart and answers everything else as missing.
fn daemon() -> fake_podman::FakePodman {
	fake_podman::start(|method, target| {
		if method == "POST" && target.contains("/restart") {
			(200, String::new())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	})
}

/// A restart rule over `root` for the one container of `web`.
fn restart_entry(root: &std::path::Path) -> RuleEntry {
	RuleEntry {
		running: true,
		service_name: "web".into(),
		container_name: "proj-web-1".into(),
		rule: WatchRule {
			path: "./src".into(),
			action: WatchAction::Restart,
			..Default::default()
		},
		abs_path: root.to_path_buf(),
		build_context_abs: None,
		build_context_patterns: Vec::new(),
		mounts: Arc::new(Vec::new()),
		shape: RuleShape::Directory,
		uploads: Default::default(),
		refused_removals: Default::default(),
	}
}

#[tokio::test]
async fn a_watch_restart_of_an_ordinary_service_reads_nothing_back() {
	let dir = tempfile::tempdir().unwrap();
	let base = dir.path().canonicalize().unwrap();
	let fake = daemon();
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), base.clone());
	let file = crate::parse_str(
		"services:\n  web:\n    image: alpine:latest\n    develop:\n      watch:\n        - path: ./src\n          action: restart\n",
	)
	.unwrap();
	let entry = restart_entry(&base.join("src"));
	let path = base.join("src").join("a.txt");
	let mut ensured = HashSet::new();

	engine
		.dispatch_action(&file, &path, &entry, &mut ensured, false)
		.await
		.unwrap();

	let requests = fake.requests.lock().unwrap().clone();
	assert_eq!(
		requests.iter().filter(|r| r.contains("/restart")).count(),
		1,
		"the restart was not sent once: {requests:?}"
	);
	assert!(
		requests
			.iter()
			.all(|r| !r.contains("/json") && !r.contains("/logs")),
		"an ordinary service was inspected or its log read after the restart: {requests:?}"
	);
}

/// A restart rule whose service is not in the file: the restart is sent once,
/// there is no service to settle, and nothing is inspected.
#[tokio::test]
async fn a_watch_restart_of_a_service_missing_from_the_file_restarts_once_and_reads_nothing() {
	let dir = tempfile::tempdir().unwrap();
	let base = dir.path().canonicalize().unwrap();
	let fake = fake_podman::start(|method, target| {
		if method == "POST" && target.contains("/restart") {
			(204, String::new())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), base.clone());
	let file = crate::parse_str("services:\n  other:\n    image: alpine:latest\n").unwrap();
	let entry = restart_entry(&base.join("src"));
	let path = base.join("src").join("a.txt");
	let mut ensured = HashSet::new();

	engine
		.dispatch_action(&file, &path, &entry, &mut ensured, false)
		.await
		.unwrap();

	let requests = fake.requests.lock().unwrap().clone();
	assert_eq!(
		requests.iter().filter(|r| r.contains("/restart")).count(),
		1,
		"the restart was not sent once: {requests:?}"
	);
	assert!(
		requests.iter().all(|r| !r.contains("/json")),
		"a missing service was inspected after the restart: {requests:?}"
	);
}
