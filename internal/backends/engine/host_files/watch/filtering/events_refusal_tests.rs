//! Unit tests for refused removals: a removal the container refuses is held
//! until an event names its path, and the overflow recovery respects the hold.

use std::collections::HashSet;
use std::fs;
use std::sync::atomic::AtomicBool;

use crate::backends::engine::host_files::watch::overflow::overflow_tests::{
	exec_argvs, fake_with_failing_exec, rule,
};
use crate::engine::Engine;

/// A failed removal keeps its path in the upload record: the path is still
/// remembered after the failure.
#[tokio::test]
async fn a_failed_removal_keeps_the_path_for_the_next_overflow() {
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
	assert!(
		rules[0]
			.uploads
			.lock()
			.unwrap()
			.contains(&src.join("old.py")),
		"the refused removal was forgotten"
	);

	let second = AtomicBool::new(true);
	engine
		.recover_from_overflow(&second, &rules, &mut ensured)
		.await;
	let removals = exec_argvs(&fake)
		.into_iter()
		.filter(|argv| argv.first().map(String::as_str) == Some("rm"))
		.count();
	// The first overflow tries the one-path batch once: one `rm`. The second
	// tries none, because the refused path is held.
	assert_eq!(
		removals, 1,
		"the second overflow tried the refused removal again"
	);
}

/// A refused removal is tried again once an event names its path: the hold
/// lasts until an event names the path, so the next overflow retries it.
#[tokio::test]
async fn an_event_naming_a_refused_path_lets_the_next_overflow_retry_its_removal() {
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
	let removals = || {
		exec_argvs(&fake)
			.into_iter()
			.filter(|argv| argv.first().map(String::as_str) == Some("rm"))
			.count()
	};
	// The event's own removal is refused as well; only the outcome matters here.
	let _ = engine
		.maybe_sync(&rules[0], &src.join("old.py"), &mut ensured)
		.await;
	let after_event = removals();

	let second = AtomicBool::new(true);
	engine
		.recover_from_overflow(&second, &rules, &mut ensured)
		.await;
	assert_eq!(
		removals() - after_event,
		1,
		"an event named the refused path, yet the next overflow did not retry the removal"
	);
}

/// Without a listing, a rule whose service has no running replica is named as
/// failed, and the start does not claim the replicas were reached.
#[tokio::test]
async fn a_rule_without_a_listing_is_named_failed_without_the_reached_no_container_warning() {
	let dir = tempfile::tempdir().unwrap();
	let src = dir.path().canonicalize().unwrap().join("src");
	fs::create_dir(&src).unwrap();
	fs::write(src.join("a.py"), b"print(1)").unwrap();
	let fake = fake_with_failing_exec();
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), dir.path().to_path_buf());
	let mut rules = vec![rule(&src)];
	rules[0].running = false;
	let mut ensured = HashSet::new();
	let logs = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
	let _guard = tracing::subscriber::set_default(crate::ui::log::capture(logs.clone()));
	tracing::callsite::rebuild_interest_cache();

	let failed = engine
		.sync_all_with(&rules, &mut ensured, "initial sync", &None)
		.await;

	let text = String::from_utf8(logs.lock().unwrap().clone()).unwrap();
	assert_eq!(
		failed,
		vec![format!("web:{}", rules[0].rule.path)],
		"{text}"
	);
	assert!(
		!text.contains("reached no container"),
		"the start claimed the replicas were reached: {text}"
	);
}

/// A refused removal whose host path cannot be checked any more is not tried
/// again by the next overflow: the hold stays in place.
#[cfg(unix)]
#[tokio::test]
async fn an_unreadable_refused_path_is_not_removed_again_by_the_next_overflow() {
	use std::os::unix::fs::PermissionsExt;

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
	let removals = || {
		exec_argvs(&fake)
			.into_iter()
			.filter(|argv| argv.first().map(String::as_str) == Some("rm"))
			.count()
	};
	let before = removals();
	let held_before = rules[0].refused_removals.lock().unwrap().len();

	// The host folder can no longer be read, so the path cannot be checked.
	fs::set_permissions(&src, fs::Permissions::from_mode(0o000)).unwrap();
	let second = AtomicBool::new(true);
	engine
		.recover_from_overflow(&second, &rules, &mut ensured)
		.await;
	let held_after = rules[0].refused_removals.lock().unwrap().len();
	fs::set_permissions(&src, fs::Permissions::from_mode(0o755)).unwrap();

	assert_eq!(
		removals(),
		before,
		"the next overflow tried the refused removal again on an unreadable path"
	);
	assert_eq!(held_after, held_before, "the hold was dropped");
	assert_eq!(
		held_before, 1,
		"the first overflow did not hold the refused path"
	);
}

/// A refused removal whose file comes back is forgotten by the next overflow,
/// which uploads it; a later removal of the same file is tried once more.
#[tokio::test]
async fn a_held_removal_is_forgotten_once_its_file_is_back_and_tried_again_later() {
	let dir = tempfile::tempdir().unwrap();
	let src = dir.path().canonicalize().unwrap().join("src");
	fs::create_dir(&src).unwrap();
	fs::write(src.join("old.py"), b"print(1)").unwrap();
	let fake = fake_with_failing_exec();
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), dir.path().to_path_buf());
	let rules = vec![rule(&src)];
	let mut ensured = HashSet::new();
	engine.sync_all(&rules, &mut ensured, "initial sync").await;
	let removals = || {
		exec_argvs(&fake)
			.into_iter()
			.filter(|argv| argv.first().map(String::as_str) == Some("rm"))
			.count()
	};

	fs::remove_file(src.join("old.py")).unwrap();
	engine
		.recover_from_overflow(&AtomicBool::new(true), &rules, &mut ensured)
		.await;
	assert_eq!(
		removals(),
		1,
		"the first overflow must try the removal once"
	);

	fs::write(src.join("old.py"), b"print(1)").unwrap();
	engine
		.recover_from_overflow(&AtomicBool::new(true), &rules, &mut ensured)
		.await;
	assert!(
		rules[0].refused_removals.lock().unwrap().is_empty(),
		"the hold for a path that is present again was kept"
	);
	assert_eq!(
		removals(),
		1,
		"the overflow that uploads the file must not remove it"
	);

	fs::remove_file(src.join("old.py")).unwrap();
	engine
		.recover_from_overflow(&AtomicBool::new(true), &rules, &mut ensured)
		.await;
	assert_eq!(
		removals(),
		2,
		"the later overflow must run exactly one more removal"
	);
}

/// A resync that read an empty listing, for a service without a running
/// replica, names nothing as failed and does not claim a replica was reached.
#[tokio::test]
async fn a_resync_with_an_empty_listing_names_the_rule_and_claims_no_replica_was_reached() {
	let dir = tempfile::tempdir().unwrap();
	let src = dir.path().canonicalize().unwrap().join("src");
	fs::create_dir(&src).unwrap();
	fs::write(src.join("a.py"), b"print(1)").unwrap();
	let fake = fake_with_failing_exec();
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), dir.path().to_path_buf());
	let mut rules = vec![rule(&src)];
	rules[0].running = false;
	let mut ensured = HashSet::new();
	let logs = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
	let _guard = tracing::subscriber::set_default(crate::ui::log::capture(logs.clone()));
	tracing::callsite::rebuild_interest_cache();

	let failed = engine
		.sync_all_with(&rules, &mut ensured, "resync", &Some(Vec::new()))
		.await;

	let text = String::from_utf8(logs.lock().unwrap().clone()).unwrap();
	assert_eq!(
		failed.len(),
		1,
		"the rule is named failed once: {failed:?} {text}"
	);
	assert!(failed[0].starts_with("web:"), "{failed:?}");
	assert!(
		!text.contains("reached no container"),
		"the resync claimed the replicas were reached: {text}"
	);
}
