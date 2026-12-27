//! Tests of the replicas of a scaled service: each running replica gets one action
//! of each kind, and a replica started later is not left out.

use std::collections::HashSet;
use std::fs;
use std::sync::{Arc, Mutex};

use crate::compose::types::{WatchAction, WatchRule};
use crate::engine::{fake_podman, Engine};

use super::super::RuleEntry;
use super::overflow_tests::{answer, fake_with_listing, listing_in, listing_of, rule};

/// A compose file whose service `web` is scaled to two replicas.
pub(in crate::backends::engine::host_files::watch) fn scaled_file(
) -> crate::compose::types::ComposeFile {
	crate::parse_str("services:\n  web:\n    image: alpine:latest\n    scale: 2\n").unwrap()
}

/// A restart rule over `root`, the other action a change can take.
pub(in crate::backends::engine::host_files::watch) fn restart_rule(
	root: &std::path::Path,
) -> RuleEntry {
	RuleEntry {
		rule: WatchRule {
			path: "./src".to_string(),
			action: WatchAction::Restart,
			..Default::default()
		},
		..rule(root)
	}
}

/// Dispatch one change of `path` through `rules`, as the watch loop does.
pub(in crate::backends::engine::host_files::watch) async fn dispatch_change(
	engine: &Engine,
	file: &crate::compose::types::ComposeFile,
	path: &std::path::Path,
	rules: &[RuleEntry],
) {
	let mut state = super::super::WatchState {
		ensured: HashSet::new(),
		legacy_ignored_warned: HashSet::new(),
		legacy_included_warned: HashSet::new(),
		link_skip_warned: HashSet::new(),
		lock_per_action: false,
	};
	let mut done = HashSet::new();
	engine
		.dispatch_batch(file, &[path.to_path_buf()], rules, &mut state, &mut done)
		.await;
}

/// The requests the fake answered that start with `method` and mention `part`.
pub(in crate::backends::engine::host_files::watch) fn requests_to(
	fake: &fake_podman::FakePodman,
	method: &str,
	part: &str,
) -> usize {
	fake.requests
		.lock()
		.unwrap()
		.iter()
		.filter(|r| r.starts_with(&format!("{method} ")) && r.contains(part))
		.count()
}

/// Each named container got one upload and one restart.
pub(in crate::backends::engine::host_files::watch) fn assert_one_upload_and_restart_each(
	fake: &fake_podman::FakePodman,
	names: &[&str],
) {
	for name in names {
		let uploads = requests_to(fake, "PUT", &format!("/containers/{name}/"));
		let restarts = requests_to(fake, "POST", &format!("/containers/{name}/restart"));
		assert_eq!(
			(uploads, restarts),
			(1, 1),
			"{name} was not acted on once per kind"
		);
	}
}

/// A service scaled to two that is stopped when the session starts keeps one
/// entry per rule, and a later change reaches each container once.
#[tokio::test]
async fn a_stopped_service_scaled_to_two_acts_once_on_each_replica() {
	let dir = tempfile::tempdir().unwrap();
	let src = dir.path().canonicalize().unwrap().join("src");
	fs::create_dir(&src).unwrap();
	fs::write(src.join("main.rs"), b"fn main() {}").unwrap();
	let listing = Arc::new(Mutex::new(listing_in(
		&[("proj-web-1", "id-1"), ("proj-web-2", "id-2")],
		"exited",
	)));
	let fake = fake_with_listing(listing.clone());
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), dir.path().to_path_buf());
	let file = scaled_file();
	let service = &file.services["web"];
	let sync = engine.per_replica(rule(&src), service).await;
	let restart = engine.per_replica(restart_rule(&src), service).await;
	assert_eq!(sync.len(), 1, "one entry per rule when nothing runs");
	assert_eq!(restart.len(), 1, "one entry per rule when nothing runs");

	*listing.lock().unwrap() = listing_of(&[("proj-web-1", "id-1"), ("proj-web-2", "id-2")]);
	let rules: Vec<RuleEntry> = sync.into_iter().chain(restart).collect();
	dispatch_change(&engine, &file, &src.join("main.rs"), &rules).await;

	assert_one_upload_and_restart_each(&fake, &["proj-web-1", "proj-web-2"]);
}

/// With one of two replicas running at the start, the second started later gets
/// one action of each kind, and the running one is not acted on twice.
#[tokio::test]
async fn a_replica_started_later_gets_one_action_beside_the_running_one() {
	let dir = tempfile::tempdir().unwrap();
	let src = dir.path().canonicalize().unwrap().join("src");
	fs::create_dir(&src).unwrap();
	fs::write(src.join("main.rs"), b"fn main() {}").unwrap();
	let listing = Arc::new(Mutex::new(listing_of(&[("proj-web-1", "id-1")])));
	let fake = fake_with_listing(listing.clone());
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), dir.path().to_path_buf());
	let file = scaled_file();
	let service = &file.services["web"];
	let sync = engine.per_replica(rule(&src), service).await;
	let restart = engine.per_replica(restart_rule(&src), service).await;
	assert_eq!(
		sync.len(),
		2,
		"a running entry and a placeholder for the other"
	);

	*listing.lock().unwrap() = listing_of(&[("proj-web-1", "id-1"), ("proj-web-2", "id-2")]);
	let rules: Vec<RuleEntry> = sync.into_iter().chain(restart).collect();
	dispatch_change(&engine, &file, &src.join("main.rs"), &rules).await;

	assert_one_upload_and_restart_each(&fake, &["proj-web-1", "proj-web-2"]);
}

/// A rule whose upload fails on both running replicas is named once in the
/// overflow warning, not once per replica.
#[tokio::test]
async fn a_rule_failing_on_two_replicas_is_named_once_after_the_overflow() {
	let dir = tempfile::tempdir().unwrap();
	let src = dir.path().canonicalize().unwrap().join("src");
	fs::create_dir(&src).unwrap();
	fs::write(src.join("main.rs"), b"fn main() {}").unwrap();
	let listing = listing_of(&[("proj-web-1", "id-1"), ("proj-web-2", "id-2")]);
	let fake = fake_podman::start(move |method, target| {
		if method == "GET" && target.contains("/containers/json") {
			(200, listing.clone())
		} else if method == "PUT" {
			(500, r#"{"message":"refused"}"#.to_string())
		} else {
			answer(method, target)
		}
	});
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), dir.path().to_path_buf());
	let file = scaled_file();
	let rules = engine.per_replica(rule(&src), &file.services["web"]).await;
	let mut ensured = HashSet::new();

	let failed = engine.sync_all(&rules, &mut ensured, "resync").await;

	assert_eq!(Engine::rules_not_recovered(&rules, &failed), ["web:./src"]);
}
