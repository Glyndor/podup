//! A placeholder entry leaves out the containers that have their own running
//! entry, compared by name, and a running entry's record belongs to the
//! container it was made for. Each live container gets one action per change.

use std::collections::HashSet;
use std::fs;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use crate::engine::Engine;

use super::super::RuleEntry;
use super::overflow_tests::{
	exec_argvs, exec_targets, fake_with_failing_exec, fake_with_listing, listing_of, rule,
};
use super::scaled_tests::{
	assert_one_upload_and_restart_each, dispatch_change, requests_to, restart_rule, scaled_file,
};

/// Scale two, `web-2` stopped at the start: the running `web-1` is recreated
/// under the same name with a new id. One change reaches it once.
#[tokio::test]
async fn a_recreated_running_replica_gets_one_upload_and_one_restart() {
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
	assert_eq!(sync.len(), 2, "a running entry and a placeholder for web-2");

	*listing.lock().unwrap() = listing_of(&[("proj-web-1", "id-1b")]);
	let rules: Vec<RuleEntry> = sync.into_iter().chain(restart).collect();
	dispatch_change(&engine, &file, &src.join("main.rs"), &rules).await;

	assert_one_upload_and_restart_each(&fake, &["proj-web-1"]);
	assert_eq!(requests_to(&fake, "PUT", "/containers/proj-web-2/"), 0);
}

/// `web-1` runs, a leftover `proj-web-3` runs too, and `web-2` is declared but
/// stopped. `web-2` starts later and gets exactly one action of each kind.
#[tokio::test]
async fn a_declared_replica_started_later_is_not_hidden_by_a_leftover() {
	let dir = tempfile::tempdir().unwrap();
	let src = dir.path().canonicalize().unwrap().join("src");
	fs::create_dir(&src).unwrap();
	fs::write(src.join("main.rs"), b"fn main() {}").unwrap();
	let listing = Arc::new(Mutex::new(listing_of(&[
		("proj-web-1", "id-1"),
		("proj-web-3", "id-3"),
	])));
	let fake = fake_with_listing(listing.clone());
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), dir.path().to_path_buf());
	let file = scaled_file();
	let service = &file.services["web"];
	let sync = engine.per_replica(rule(&src), service).await;
	let restart = engine.per_replica(restart_rule(&src), service).await;
	assert_eq!(
		sync.len(),
		3,
		"two running entries and one placeholder for web-2"
	);

	*listing.lock().unwrap() = listing_of(&[
		("proj-web-1", "id-1"),
		("proj-web-2", "id-2"),
		("proj-web-3", "id-3"),
	]);
	let rules: Vec<RuleEntry> = sync.into_iter().chain(restart).collect();
	dispatch_change(&engine, &file, &src.join("main.rs"), &rules).await;

	assert_one_upload_and_restart_each(&fake, &["proj-web-1", "proj-web-2", "proj-web-3"]);
}

/// A running entry's record holds what it uploaded to the container it was made
/// for. Once that replica is recreated under the same name, a removal is not
/// sent to the new one for a file it never received.
#[tokio::test]
async fn a_recreated_running_replica_gets_no_removal_it_never_received() {
	let dir = tempfile::tempdir().unwrap();
	let src = dir.path().canonicalize().unwrap().join("src");
	fs::create_dir(&src).unwrap();
	fs::write(src.join("old.py"), b"print(1)").unwrap();
	let listing = Arc::new(Mutex::new(listing_of(&[("proj-web-1", "id-1")])));
	let fake = fake_with_listing(listing.clone());
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), dir.path().to_path_buf());
	let file = scaled_file();
	let rules = engine.per_replica(rule(&src), &file.services["web"]).await;
	let mut ensured = HashSet::new();
	// The change is made through the running entry itself, so its own record holds it.
	let running: Vec<RuleEntry> = rules.iter().filter(|e| e.running).cloned().collect();
	engine.sync_all(&running, &mut ensured, "watch").await;

	*listing.lock().unwrap() = listing_of(&[("proj-web-1", "id-2")]);
	fs::remove_file(src.join("old.py")).unwrap();
	let overflow = AtomicBool::new(true);
	engine
		.recover_from_overflow(&overflow, &rules, &mut ensured)
		.await;

	let argvs = exec_argvs(&fake);
	assert!(
		!argvs
			.iter()
			.any(|argv| argv == &["rm", "-rf", "--", "/app/old.py"]),
		"the recreated replica was sent a removal of old.py it never received: {argvs:?}"
	);
}

/// A change warns that a service has no running replica only when no entry of
/// the rule covers a replica that runs, and then once per service in the batch.
#[tokio::test]
async fn the_no_running_replica_warning_follows_the_placeholder_cover() {
	let buffer = Arc::new(Mutex::new(Vec::new()));
	let _log = tracing::subscriber::set_default(crate::ui::log::capture(buffer.clone()));
	let dir = tempfile::tempdir().unwrap();
	let src = dir.path().canonicalize().unwrap().join("src");
	fs::create_dir(&src).unwrap();
	fs::write(src.join("main.rs"), b"fn main() {}").unwrap();
	fs::write(src.join("lib.rs"), b"fn lib() {}").unwrap();
	let file = scaled_file();
	let service = &file.services["web"];

	// web-1 runs: the placeholder covers it and writes no warning.
	let listing = Arc::new(Mutex::new(listing_of(&[("proj-web-1", "id-1")])));
	let fake = fake_with_listing(listing.clone());
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), dir.path().to_path_buf());
	let rules = engine.per_replica(rule(&src), service).await;
	dispatch_change(&engine, &file, &src.join("main.rs"), &rules).await;
	let text = String::from_utf8(buffer.lock().unwrap().clone()).unwrap();
	assert!(!text.contains("no running replica"), "{text}");

	// Nothing runs: the one placeholder covers nothing and warns once for both paths.
	*listing.lock().unwrap() = "[]".to_string();
	let rules = engine.per_replica(rule(&src), service).await;
	let mut state = super::super::WatchState {
		ensured: HashSet::new(),
		legacy_ignored_warned: HashSet::new(),
		legacy_included_warned: HashSet::new(),
		link_skip_warned: HashSet::new(),
		lock_per_action: false,
	};
	let mut done = HashSet::new();
	let paths = [src.join("main.rs"), src.join("lib.rs")];
	engine
		.dispatch_batch(&file, &paths, &rules, &mut state, &mut done)
		.await;
	let text = String::from_utf8(buffer.lock().unwrap().clone()).unwrap();
	assert_eq!(text.matches("no running replica").count(), 1, "{text}");
}

/// Replica `web-1` is recreated under the same name. A file uploaded after it,
/// then deleted on the host, is removed from the new container once.
#[tokio::test]
async fn an_upload_after_a_recreation_is_removed_from_the_new_replica_once() {
	let dir = tempfile::tempdir().unwrap();
	let src = dir.path().canonicalize().unwrap().join("src");
	fs::create_dir(&src).unwrap();
	let listing = Arc::new(Mutex::new(listing_of(&[("proj-web-1", "id-1")])));
	let fake = fake_with_listing(listing.clone());
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), dir.path().to_path_buf());
	let file = scaled_file();
	let rules = engine.per_replica(rule(&src), &file.services["web"]).await;
	*listing.lock().unwrap() = listing_of(&[("proj-web-1", "id-2")]);
	fs::write(src.join("new.py"), b"print(2)").unwrap();
	dispatch_change(&engine, &file, &src.join("new.py"), &rules).await;

	fs::remove_file(src.join("new.py")).unwrap();
	let mut ensured = HashSet::new();
	engine
		.recover_from_overflow(&AtomicBool::new(true), &rules, &mut ensured)
		.await;

	let targets = exec_targets(&fake, &["rm", "-rf", "--", "/app/new.py"]);
	assert_eq!(
		targets.len(),
		1,
		"new.py was removed {} times",
		targets.len()
	);
	assert!(
		targets[0].contains("/containers/proj-web-1/exec"),
		"{targets:?}"
	);
}

/// A file uploaded only to the replica that was later recreated is not removed
/// from the new one.
#[tokio::test]
async fn a_file_uploaded_before_a_recreation_is_not_removed_from_the_new_replica() {
	let dir = tempfile::tempdir().unwrap();
	let src = dir.path().canonicalize().unwrap().join("src");
	fs::create_dir(&src).unwrap();
	fs::write(src.join("old.py"), b"print(1)").unwrap();
	let listing = Arc::new(Mutex::new(listing_of(&[("proj-web-1", "id-1")])));
	let fake = fake_with_listing(listing.clone());
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), dir.path().to_path_buf());
	let file = scaled_file();
	let rules = engine.per_replica(rule(&src), &file.services["web"]).await;
	dispatch_change(&engine, &file, &src.join("old.py"), &rules).await;

	*listing.lock().unwrap() = listing_of(&[("proj-web-1", "id-2")]);
	fs::remove_file(src.join("old.py")).unwrap();
	let mut ensured = HashSet::new();
	engine
		.recover_from_overflow(&AtomicBool::new(true), &rules, &mut ensured)
		.await;

	let targets = exec_targets(&fake, &["rm", "-rf", "--", "/app/old.py"]);
	assert!(
		targets.is_empty(),
		"removed from the new replica: {targets:?}"
	);
}

/// A replica that is not recreated keeps its record across batches, so a file
/// uploaded in an earlier batch is removed once it is deleted.
#[tokio::test]
async fn a_replica_not_recreated_keeps_its_record_across_batches() {
	let dir = tempfile::tempdir().unwrap();
	let src = dir.path().canonicalize().unwrap().join("src");
	fs::create_dir(&src).unwrap();
	fs::write(src.join("old.py"), b"print(1)").unwrap();
	fs::write(src.join("other.py"), b"print(2)").unwrap();
	let listing = Arc::new(Mutex::new(listing_of(&[("proj-web-1", "id-1")])));
	let fake = fake_with_listing(listing.clone());
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), dir.path().to_path_buf());
	let file = scaled_file();
	let rules = engine.per_replica(rule(&src), &file.services["web"]).await;
	dispatch_change(&engine, &file, &src.join("old.py"), &rules).await;
	dispatch_change(&engine, &file, &src.join("other.py"), &rules).await;

	fs::remove_file(src.join("old.py")).unwrap();
	let mut ensured = HashSet::new();
	engine
		.recover_from_overflow(&AtomicBool::new(true), &rules, &mut ensured)
		.await;

	let targets = exec_targets(&fake, &["rm", "-rf", "--", "/app/old.py"]);
	assert_eq!(targets.len(), 1, "{targets:?}");
	assert!(
		targets[0].contains("/containers/proj-web-1/exec"),
		"{targets:?}"
	);
}

/// An event for a path whose removal the container refused tries that removal
/// again, and the overflow after it tries it once more.
#[tokio::test]
async fn a_change_to_a_refused_path_tries_its_removal_again() {
	let dir = tempfile::tempdir().unwrap();
	let src = dir.path().canonicalize().unwrap().join("src");
	fs::create_dir(&src).unwrap();
	fs::write(src.join("old.py"), b"print(1)").unwrap();
	let fake = fake_with_failing_exec();
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), dir.path().to_path_buf());
	let rules = vec![rule(&src)];
	let mut ensured = HashSet::new();
	engine.sync_all(&rules, &mut ensured, "initial sync").await;

	fs::remove_file(src.join("old.py")).unwrap();
	let first = AtomicBool::new(true);
	engine
		.recover_from_overflow(&first, &rules, &mut ensured)
		.await;

	let file = crate::parse_str("services:\n  web:\n    image: alpine:latest\n").unwrap();
	let event = engine
		.dispatch_action(&file, &src.join("old.py"), &rules[0], &mut ensured, false)
		.await;
	assert!(event.is_err(), "the container still refuses the removal");

	let second = AtomicBool::new(true);
	engine
		.recover_from_overflow(&second, &rules, &mut ensured)
		.await;
	let removals = exec_argvs(&fake)
		.into_iter()
		.filter(|argv| argv.first().map(String::as_str) == Some("rm"))
		.count();
	assert_eq!(
		removals, 3,
		"the event and the overflow after it did not each try the removal"
	);
}
