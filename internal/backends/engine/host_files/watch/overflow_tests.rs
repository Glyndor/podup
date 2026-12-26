//! After the event queue overflows, the resync removes the container copies of
//! the files the host no longer has, so a deletion whose event was dropped is
//! still mirrored.

use std::collections::HashSet;
use std::fs;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use crate::compose::types::{WatchAction, WatchRule};
use crate::engine::fake_podman;
use crate::engine::Engine;

use super::{RuleEntry, RuleShape};

/// The answer of the fake to every request but the replica listing.
pub(super) fn answer(method: &str, target: &str) -> (u16, String) {
	if method == "PUT" {
		(200, String::new())
	} else if method == "POST" && target.ends_with("/exec") {
		(200, r#"{"Id":"exec-1"}"#.to_string())
	} else if method == "POST" && target.ends_with("/start") {
		(200, String::new())
	} else if method == "GET" && target.contains("/exec/") {
		(200, r#"{"ExitCode":0}"#.to_string())
	} else {
		(404, r#"{"message":"not found"}"#.to_string())
	}
}

pub(super) fn fake() -> fake_podman::FakePodman {
	fake_podman::start(answer)
}

/// A fake whose replica listing is `listing`, read at each request, so a test
/// can change which replicas run.
pub(super) fn fake_with_listing(listing: Arc<Mutex<String>>) -> fake_podman::FakePodman {
	fake_podman::start(move |method, target| {
		if method == "GET" && target.contains("/containers/json") {
			(200, listing.lock().unwrap().clone())
		} else {
			answer(method, target)
		}
	})
}

/// The replica listing of the containers `replicas` (name, id) in `state`.
pub(super) fn listing_in(replicas: &[(&str, &str)], state: &str) -> String {
	let items: Vec<String> = replicas
		.iter()
		.map(|(name, id)| {
			format!(
				r#"{{"Id":"{id}","Names":["/{name}"],"State":"{state}","Labels":{{"podup.service":"web","podup.config-hash":"h"}}}}"#
			)
		})
		.collect();
	format!("[{}]", items.join(","))
}

/// The replica listing of the running containers `replicas`, as (name, id).
pub(super) fn listing_of(replicas: &[(&str, &str)]) -> String {
	listing_in(replicas, "running")
}

/// The container each exec whose command is `argv` was created in.
pub(super) fn exec_targets(fake: &fake_podman::FakePodman, argv: &[&str]) -> Vec<String> {
	let requests = fake.requests.lock().unwrap().clone();
	let bodies = fake.bodies.lock().unwrap().clone();
	requests
		.iter()
		.zip(bodies.iter())
		.filter(|(_, body)| {
			serde_json::from_slice::<serde_json::Value>(body)
				.ok()
				.and_then(|value| value.get("Cmd").cloned())
				.and_then(|cmd| serde_json::from_value::<Vec<String>>(cmd).ok())
				.is_some_and(|cmd| cmd.iter().map(String::as_str).eq(argv.iter().copied()))
		})
		.map(|(request, _)| request.clone())
		.collect()
}

/// The rule of a service with no running replica at the start: the entry the
/// session keeps for it, not running.
pub(super) fn stopped_rule(root: &std::path::Path) -> RuleEntry {
	RuleEntry {
		running: false,
		..rule(root)
	}
}

/// Upload the rule's tree to the replicas that run now, as a change of the rule
/// does: the same entries the watch loop acts on.
pub(super) async fn upload_to_running(
	engine: &Engine,
	template: &RuleEntry,
	ensured: &mut HashSet<(String, String)>,
) {
	let file = crate::parse_str("services:\n  web:\n    image: alpine:latest\n").unwrap();
	let targets = engine.running_entries(&file, template).await;
	engine.sync_all(&targets, ensured, "watch").await;
}

/// The argv of every exec the fake was asked to run.
pub(super) fn exec_argvs(fake: &fake_podman::FakePodman) -> Vec<Vec<String>> {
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

/// A sync rule over `root` that uploads its whole tree at startup, as the
/// initial sync does.
pub(super) fn rule(root: &std::path::Path) -> RuleEntry {
	RuleEntry {
		running: true,
		service_name: "web".to_string(),
		container_name: "proj-web-1".to_string(),
		rule: WatchRule {
			path: "./src".to_string(),
			action: WatchAction::Sync,
			target: Some("/app".to_string()),
			initial_sync: true,
			..Default::default()
		},
		abs_path: root.to_path_buf(),
		build_context_abs: None,
		build_context_patterns: Vec::new(),
		mounts: std::sync::Arc::new(Vec::new()),
		shape: RuleShape::Directory,
		uploads: Default::default(),
	}
}

#[tokio::test]
async fn a_resync_after_overflow_removes_a_file_the_host_deleted_meanwhile() {
	let dir = tempfile::tempdir().unwrap();
	let src = dir.path().canonicalize().unwrap().join("src");
	fs::create_dir(&src).unwrap();
	fs::write(src.join("old.py"), b"print(1)").unwrap();
	let fake = fake();
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), dir.path().to_path_buf());
	let rules = vec![rule(&src)];
	let mut ensured = HashSet::new();
	engine.sync_all(&rules, &mut ensured, "initial sync").await;

	// The deletion is one of the events the full queue dropped.
	fs::remove_file(src.join("old.py")).unwrap();
	let overflow = AtomicBool::new(true);
	engine
		.recover_from_overflow(&overflow, &rules, &mut ensured)
		.await;

	let argvs = exec_argvs(&fake);
	assert!(
		argvs
			.iter()
			.any(|argv| argv == &["rm", "-rf", "--", "/app/old.py"]),
		"the container still holds old.py after the resync: {argvs:?}"
	);
}

/// A directory the host removed while events were dropped is removed from the
/// container once, as a whole, and not once for each file it held.
#[tokio::test]
async fn a_resync_after_overflow_removes_a_removed_directory_once() {
	let dir = tempfile::tempdir().unwrap();
	let src = dir.path().canonicalize().unwrap().join("src");
	fs::create_dir_all(src.join("d")).unwrap();
	fs::write(src.join("d").join("a.py"), b"print(1)").unwrap();
	fs::write(src.join("d").join("b.py"), b"print(2)").unwrap();
	let fake = fake();
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), dir.path().to_path_buf());
	let rules = vec![rule(&src)];
	let mut ensured = HashSet::new();
	engine.sync_all(&rules, &mut ensured, "initial sync").await;

	fs::remove_dir_all(src.join("d")).unwrap();
	let overflow = AtomicBool::new(true);
	engine
		.recover_from_overflow(&overflow, &rules, &mut ensured)
		.await;

	let removals: Vec<Vec<String>> = exec_argvs(&fake)
		.into_iter()
		.filter(|argv| argv.first().map(String::as_str) == Some("rm"))
		.collect();
	assert_eq!(removals, [["rm", "-rf", "--", "/app/d"]]);
}

#[tokio::test]
async fn a_resync_after_overflow_keeps_the_files_the_host_still_has() {
	let dir = tempfile::tempdir().unwrap();
	let src = dir.path().canonicalize().unwrap().join("src");
	fs::create_dir(&src).unwrap();
	fs::write(src.join("keep.py"), b"print(1)").unwrap();
	let fake = fake();
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), dir.path().to_path_buf());
	let rules = vec![rule(&src)];
	let mut ensured = HashSet::new();
	engine.sync_all(&rules, &mut ensured, "initial sync").await;

	let overflow = AtomicBool::new(true);
	engine
		.recover_from_overflow(&overflow, &rules, &mut ensured)
		.await;

	let argvs = exec_argvs(&fake);
	assert!(
		!argvs
			.iter()
			.any(|argv| argv.first().map(String::as_str) == Some("rm")),
		"a file the host still has was removed: {argvs:?}"
	);
}

/// A rule whose upload record is full is named after an overflow, so the
/// deletions it may have missed are not silent.
#[test]
fn a_rule_whose_record_is_full_is_named_after_the_overflow() {
	let root = std::path::Path::new("/p/src");
	let rules = vec![rule(root)];
	{
		let mut uploads = rules[0].uploads.lock().unwrap();
		for i in 0..=super::filtering::uploads::UPLOAD_RECORD_CAP {
			uploads.remember(std::path::Path::new(&format!("/p/src/f{i}")));
		}
	}
	assert_eq!(
		Engine::rules_with_truncated_record(&rules),
		vec!["web:./src".to_string()]
	);
}

/// A rule whose record has room is not named.
#[test]
fn a_rule_whose_record_has_room_is_not_named_after_the_overflow() {
	let rules = vec![rule(std::path::Path::new("/p/src"))];
	assert!(Engine::rules_with_truncated_record(&rules).is_empty());
}

/// A fake whose uploads succeed and whose execs end with status 1, as a
/// denied `rm -rf` does.
fn fake_with_failing_exec() -> fake_podman::FakePodman {
	fake_podman::start(|method, target| {
		if method == "PUT" {
			(200, String::new())
		} else if method == "POST" && target.ends_with("/exec") {
			(200, r#"{"Id":"exec-1"}"#.to_string())
		} else if method == "POST" && target.ends_with("/start") {
			(200, String::new())
		} else if method == "GET" && target.contains("/exec/") {
			(200, r#"{"ExitCode":1}"#.to_string())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	})
}

/// A removal the container refuses stays in the upload record, so the next
/// overflow tries it again.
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
	// Each overflow tries the batch, then the path alone once: two `rm`s each.
	assert_eq!(
		removals, 4,
		"the second overflow did not try the removal again"
	);
}

/// A rule whose service is stopped at the overflow is named as not covered: the
/// resync copies nothing to it, so "resynced every rule" would be false.
#[tokio::test]
async fn a_rule_with_no_running_replica_is_named_as_not_covered() {
	let dir = tempfile::tempdir().unwrap();
	let src = dir.path().canonicalize().unwrap().join("src");
	fs::create_dir(&src).unwrap();
	fs::write(src.join("keep.py"), b"print(1)").unwrap();
	let listing = Arc::new(Mutex::new("[]".to_string()));
	let fake = fake_with_listing(listing);
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), dir.path().to_path_buf());
	let rules = vec![stopped_rule(&src)];
	let mut ensured = HashSet::new();

	let failed = engine.sync_all(&rules, &mut ensured, "resync").await;

	assert_eq!(failed, ["web:./src"]);
	assert_eq!(Engine::rules_not_recovered(&rules, &failed), ["web:./src"]);
}

/// A rule whose service started after the session began is synced at the
/// overflow like any other rule, and is not named.
#[tokio::test]
async fn a_rule_whose_service_started_since_is_synced_at_the_overflow() {
	let dir = tempfile::tempdir().unwrap();
	let src = dir.path().canonicalize().unwrap().join("src");
	fs::create_dir(&src).unwrap();
	fs::write(src.join("keep.py"), b"print(1)").unwrap();
	let listing = Arc::new(Mutex::new("[]".to_string()));
	let fake = fake_with_listing(listing.clone());
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), dir.path().to_path_buf());
	let rules = vec![stopped_rule(&src)];
	let mut ensured = HashSet::new();
	*listing.lock().unwrap() = listing_of(&[("proj-web-1", "id-1")]);

	let failed = engine.sync_all(&rules, &mut ensured, "resync").await;

	assert!(failed.is_empty(), "the rule was not synced: {failed:?}");
	assert!(Engine::rules_not_recovered(&rules, &failed).is_empty());
	let record = rules[0]
		.uploads
		.lock()
		.unwrap()
		.existing_replica("id-1")
		.expect("the replica that started has no upload record");
	let remembered = record.lock().unwrap().contains(&src.join("keep.py"));
	assert!(remembered, "keep.py was not recorded for the replica");
}

/// A file uploaded to a replica that started after the session began is
/// removed from that replica after an overflow, when the host deleted it.
#[tokio::test]
async fn a_file_uploaded_to_a_replica_started_later_is_removed_after_the_overflow() {
	let dir = tempfile::tempdir().unwrap();
	let src = dir.path().canonicalize().unwrap().join("src");
	fs::create_dir(&src).unwrap();
	fs::write(src.join("old.py"), b"print(1)").unwrap();
	let listing = Arc::new(Mutex::new("[]".to_string()));
	let fake = fake_with_listing(listing.clone());
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), dir.path().to_path_buf());
	let rules = vec![stopped_rule(&src)];
	let mut ensured = HashSet::new();
	*listing.lock().unwrap() = listing_of(&[("proj-web-1", "id-1")]);
	upload_to_running(&engine, &rules[0], &mut ensured).await;

	fs::remove_file(src.join("old.py")).unwrap();
	let overflow = AtomicBool::new(true);
	engine
		.recover_from_overflow(&overflow, &rules, &mut ensured)
		.await;

	let argvs = exec_argvs(&fake);
	assert!(
		argvs
			.iter()
			.any(|argv| argv == &["rm", "-rf", "--", "/app/old.py"]),
		"the replica still holds old.py after the resync: {argvs:?}"
	);
}

/// With two replicas, a removal goes only to the one that received the file, not
/// to the replica that started later and never got it.
#[tokio::test]
async fn a_removal_reaches_only_the_replica_that_received_the_file() {
	let dir = tempfile::tempdir().unwrap();
	let src = dir.path().canonicalize().unwrap().join("src");
	fs::create_dir(&src).unwrap();
	fs::write(src.join("old.py"), b"print(1)").unwrap();
	let listing = Arc::new(Mutex::new("[]".to_string()));
	let fake = fake_with_listing(listing.clone());
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), dir.path().to_path_buf());
	let rules = vec![stopped_rule(&src)];
	let mut ensured = HashSet::new();
	*listing.lock().unwrap() = listing_of(&[("proj-web-1", "id-1")]);
	upload_to_running(&engine, &rules[0], &mut ensured).await;
	*listing.lock().unwrap() = listing_of(&[("proj-web-1", "id-1"), ("proj-web-2", "id-2")]);

	fs::remove_file(src.join("old.py")).unwrap();
	let overflow = AtomicBool::new(true);
	engine
		.recover_from_overflow(&overflow, &rules, &mut ensured)
		.await;

	let targets = exec_targets(&fake, &["rm", "-rf", "--", "/app/old.py"]);
	assert_eq!(targets.len(), 1, "the removal went to {targets:?}");
	assert!(
		targets[0].contains("/containers/proj-web-1/exec"),
		"the removal went to the replica that never got the file: {targets:?}"
	);
}

/// A replica recreated under the same name with a new id is not sent the
/// removal of a file it never received, while its own files are still removed.
#[tokio::test]
async fn a_recreated_replica_is_not_sent_removals_of_files_it_never_received() {
	let dir = tempfile::tempdir().unwrap();
	let src = dir.path().canonicalize().unwrap().join("src");
	fs::create_dir(&src).unwrap();
	fs::write(src.join("old.py"), b"print(1)").unwrap();
	let listing = Arc::new(Mutex::new("[]".to_string()));
	let fake = fake_with_listing(listing.clone());
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), dir.path().to_path_buf());
	let rules = vec![stopped_rule(&src)];
	let mut ensured = HashSet::new();
	*listing.lock().unwrap() = listing_of(&[("proj-web-1", "id-1")]);
	upload_to_running(&engine, &rules[0], &mut ensured).await;
	// The replica is recreated under the same name: it has a new id, and only the
	// files uploaded to it since are in it. old.py is gone from the host before
	// the new replica gets anything, so it is never uploaded to it.
	fs::remove_file(src.join("old.py")).unwrap();
	*listing.lock().unwrap() = listing_of(&[("proj-web-1", "id-2")]);
	fs::write(src.join("new.py"), b"print(2)").unwrap();
	upload_to_running(&engine, &rules[0], &mut ensured).await;

	fs::remove_file(src.join("new.py")).unwrap();
	let overflow = AtomicBool::new(true);
	engine
		.recover_from_overflow(&overflow, &rules, &mut ensured)
		.await;

	let new_removals = exec_targets(&fake, &["rm", "-rf", "--", "/app/new.py"]);
	assert_eq!(
		new_removals.len(),
		1,
		"new.py was not removed: {new_removals:?}"
	);
	let old_removals = exec_targets(&fake, &["rm", "-rf", "--", "/app/old.py"]);
	assert!(
		old_removals.is_empty(),
		"the recreated replica was sent a removal of old.py it never received: {old_removals:?}"
	);
}

/// A compose file whose service `web` is scaled to two replicas.
pub(super) fn scaled_file() -> crate::compose::types::ComposeFile {
	crate::parse_str("services:\n  web:\n    image: alpine:latest\n    scale: 2\n").unwrap()
}

/// A restart rule over `root`, the other action a change can take.
pub(super) fn restart_rule(root: &std::path::Path) -> RuleEntry {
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
pub(super) async fn dispatch_change(
	engine: &Engine,
	file: &crate::compose::types::ComposeFile,
	path: &std::path::Path,
	rules: &[RuleEntry],
) {
	let mut state = super::WatchState {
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
pub(super) fn requests_to(fake: &fake_podman::FakePodman, method: &str, part: &str) -> usize {
	fake.requests
		.lock()
		.unwrap()
		.iter()
		.filter(|r| r.starts_with(&format!("{method} ")) && r.contains(part))
		.count()
}

/// Each named container got one upload and one restart.
pub(super) fn assert_one_upload_and_restart_each(fake: &fake_podman::FakePodman, names: &[&str]) {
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
