//! The replicas of a dependent whose dependency is replaced in the same run: a
//! surplus replica is pruned and not restarted, and each kept replica restarts
//! exactly once, because it still lives on the replaced `c`.

use super::super::post_start_daemon::Local;
use super::super::recorded::up_replacement_recorded::first_hashes;
use super::super::restart_fixtures::{entry, STALE};
use crate::engine::Engine;

/// `b` runs two replicas and depends on `c` with a restart edge; `a` depends on `b`.
const CHAIN_B_TWO: &str = "services:\n  c:\n    image: alpine:latest\n    pull_policy: never\n  b:\n    image: alpine:latest\n    pull_policy: never\n    scale: 2\n    depends_on:\n      c:\n        condition: service_started\n        restart: true\n  a:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      b:\n        condition: service_started\n        restart: true\n";

/// The restart requests the daemon read for `name`, in order.
fn restarts_of(local: &Local, name: &str) -> Vec<String> {
	let tail = format!("/containers/{name}/restart");
	local
		.requests()
		.into_iter()
		.filter(|request| {
			request.starts_with("POST")
				&& request
					.split('?')
					.next()
					.is_some_and(|path| path.ends_with(&tail))
		})
		.collect()
}

/// The removal requests the daemon read for `name`.
fn deletes_of(local: &Local, name: &str) -> usize {
	let needle = format!("/containers/{name}");
	local
		.requests()
		.iter()
		.filter(|request| request.starts_with("DELETE") && request.contains(&needle))
		.count()
}

/// Case 1: `c` is replaced, `b` runs three replicas for two, so `b-3` is a surplus
/// that the run prunes. The two kept replicas of `b` restart once each; the pruned
/// one is not restarted, and `a-1` is not restarted because no container of `b` was
/// replaced.
#[tokio::test]
async fn a_pruned_surplus_replica_is_not_restarted_and_each_kept_one_restarts_once() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(CHAIN_B_TWO).expect("parse");
	let hashes = first_hashes(CHAIN_B_TWO, base.path()).await;
	let listing = serde_json::Value::Array(vec![
		entry("proj-c-1", "c", STALE, "running", false),
		entry("proj-b-1", "b", &hashes["proj-b-1"], "running", false),
		entry("proj-b-2", "b", &hashes["proj-b-2"], "running", false),
		entry("proj-b-3", "b", &hashes["proj-b-1"], "running", false),
		entry("proj-a-1", "a", &hashes["proj-a-1"], "running", false),
	])
	.to_string();
	let local = Local::with(vec![], &listing, None, None);
	Engine::with_base_dir(local.client(), "proj".into(), base.path().to_path_buf())
		.up(&file)
		.await
		.expect("the run succeeds");
	let seen = local.requests();
	assert_eq!(deletes_of(&local, "proj-c-1"), 1, "c is replaced: {seen:?}");
	assert_eq!(
		deletes_of(&local, "proj-b-3"),
		1,
		"b-3 is the surplus, pruned: {seen:?}"
	);
	assert_eq!(
		restarts_of(&local, "proj-b-1").len(),
		1,
		"b-1 lives on the replaced c: {seen:?}"
	);
	assert_eq!(
		restarts_of(&local, "proj-b-2").len(),
		1,
		"b-2 lives on the replaced c: {seen:?}"
	);
	assert!(
		restarts_of(&local, "proj-b-3").is_empty(),
		"the pruned b-3 is not restarted: {seen:?}"
	);
	assert!(
		restarts_of(&local, "proj-a-1").is_empty(),
		"no container of b was replaced: {seen:?}"
	);
}

/// Case 2: `c` is replaced and both replicas of `b` are kept. Exactly two restart
/// requests, one per replica of `b`, none repeated; `a-1` is not restarted.
#[tokio::test]
async fn two_kept_replicas_of_a_replaced_dependency_restart_once_each() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(CHAIN_B_TWO).expect("parse");
	let hashes = first_hashes(CHAIN_B_TWO, base.path()).await;
	let listing = serde_json::Value::Array(vec![
		entry("proj-c-1", "c", STALE, "running", false),
		entry("proj-b-1", "b", &hashes["proj-b-1"], "running", false),
		entry("proj-b-2", "b", &hashes["proj-b-2"], "running", false),
		entry("proj-a-1", "a", &hashes["proj-a-1"], "running", false),
	])
	.to_string();
	let local = Local::with(vec![], &listing, None, None);
	Engine::with_base_dir(local.client(), "proj".into(), base.path().to_path_buf())
		.up(&file)
		.await
		.expect("the run succeeds");
	let seen = local.requests();
	assert_eq!(
		restarts_of(&local, "proj-b-1").len(),
		1,
		"b-1 restarts once: {seen:?}"
	);
	assert_eq!(
		restarts_of(&local, "proj-b-2").len(),
		1,
		"b-2 restarts once: {seen:?}"
	);
	assert!(
		restarts_of(&local, "proj-a-1").is_empty(),
		"a-1 is not restarted: {seen:?}"
	);
	assert_eq!(
		local
			.requests()
			.iter()
			.filter(|r| r.contains("/restart"))
			.count(),
		2,
		"exactly two restart requests: {seen:?}"
	);
}
