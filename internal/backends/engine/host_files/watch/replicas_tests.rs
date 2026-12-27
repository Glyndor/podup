//! A watch rule acts on every replica of its service, not only the first.

use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use crate::engine::fake_podman;
use crate::engine::Engine;

use super::super::filtering::events::INITIAL_SYNC;
use super::super::placement::RuleShape;
use super::super::{RuleEntry, WatchState};

fn fake() -> fake_podman::FakePodman {
	fake_podman::start(|method, target| {
		if method == "POST" && target.ends_with("/containers/create") {
			(200, r#"{"Id":"container-1"}"#.to_string())
		} else if (method == "POST" && target.ends_with("/start")) || method == "DELETE" {
			(200, String::new())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	})
}

fn file(scale: u32) -> crate::compose::types::ComposeFile {
	crate::parse_str(&format!(
		"services:\n  web:\n    image: alpine:latest\n    scale: {scale}\n    develop:\n      watch:\n        - path: src\n          action: restart\n"
	))
	.unwrap()
}

fn template(file: &crate::compose::types::ComposeFile) -> RuleEntry {
	let rule = file.services["web"].develop.as_ref().unwrap().watch[0].clone();
	RuleEntry {
		running: true,
		service_name: "web".into(),
		container_name: String::new(),
		rule,
		abs_path: PathBuf::from("/p/src"),
		build_context_abs: None,
		build_context_patterns: vec![],
		mounts: Arc::new(vec![]),
		shape: RuleShape::Directory,
		uploads: Default::default(),
		refused_removals: Default::default(),
	}
}

fn engine(fake: &fake_podman::FakePodman) -> Engine {
	Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir())
}

#[tokio::test]
async fn a_rule_has_one_entry_per_replica() {
	let fake = fake();
	let file = file(3);
	let entries = engine(&fake)
		.per_replica(template(&file), &file.services["web"])
		.await;
	let names: Vec<_> = entries.iter().map(|e| e.container_name.as_str()).collect();
	assert_eq!(names, ["proj-web-1", "proj-web-2", "proj-web-3"]);
}

#[tokio::test]
async fn a_service_scaled_to_zero_keeps_the_one_name_it_always_had() {
	let fake = fake();
	let file = file(0);
	let entries = engine(&fake)
		.per_replica(template(&file), &file.services["web"])
		.await;
	assert_eq!(entries.len(), 1);
}

#[tokio::test]
async fn a_rebuild_recreates_every_replica_in_index_order() {
	let fake = fake();
	let engine = engine(&fake);
	engine.watch_rebuild(&file(3), "web").await.unwrap();
	let seen = fake.requests.lock().unwrap().clone();
	let creates = seen
		.iter()
		.filter(|r| r.ends_with("/containers/create"))
		.count();
	assert_eq!(creates, 3, "{seen:?}");
	let starts: Vec<_> = seen.iter().filter(|r| r.ends_with("/start")).collect();
	let order: Vec<_> = ["proj-web-1", "proj-web-2", "proj-web-3"]
		.iter()
		.map(|n| starts.iter().position(|r| r.contains(n)))
		.collect();
	assert!(order.windows(2).all(|w| w[0] < w[1]), "{starts:?}");
}

#[tokio::test]
async fn a_rebuild_that_fails_stops_before_the_next_replica() {
	let fake = fake_podman::start(|method, target| {
		if method == "POST" && target.ends_with("/containers/create") {
			(500, r#"{"message":"create refused"}"#.to_string())
		} else if method == "DELETE" {
			(200, String::new())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let engine = engine(&fake);
	assert!(engine.watch_rebuild(&file(3), "web").await.is_err());
	let seen = fake.requests.lock().unwrap().clone();
	let creates = seen
		.iter()
		.filter(|r| r.ends_with("/containers/create"))
		.count();
	assert_eq!(creates, 1, "the first failure stops the walk: {seen:?}");
}

/// One container of the `web` service for a listing: its name, its project,
/// its state and the labels given after the service and project labels.
fn container(name: &str, project: &str, state: &str, extra_labels: &str) -> String {
	format!(
		r#"{{"Id":"id-{name}","Names":["/{name}"],"State":"{state}","Labels":{{"podup.service":"web","podup.project":"{project}","podup.config-hash":"h"{extra_labels}}}}}"#
	)
}

/// A fake whose container listing holds `own` for the project, as the label
/// filter gives them. A listing without the project filter also holds a
/// running replica of another project, which the rule must not act on.
fn fake_listing(own: &[String]) -> fake_podman::FakePodman {
	let own_body = format!("[{}]", own.join(","));
	let mut every = own.to_vec();
	every.push(container("other-web-1", "other", "running", ""));
	let every_body = format!("[{}]", every.join(","));
	fake_podman::start(move |method, target| {
		if method == "GET" && target.contains("/containers/json") {
			if target.contains("podup.project") {
				(200, own_body.clone())
			} else {
				(200, every_body.clone())
			}
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	})
}

/// The names of the entries a rule has for the `web` service of `fake`.
async fn entry_names(fake: &fake_podman::FakePodman) -> Vec<String> {
	let file = file(1);
	engine(fake)
		.per_replica(template(&file), &file.services["web"])
		.await
		.into_iter()
		.map(|e| e.container_name)
		.collect()
}

/// A rule acts on the running replicas that exist, not only on the ones the
/// compose file declares: a service scaled up outside the file still gets the
/// action. A replica of another project is not one of them.
#[tokio::test]
async fn a_rule_has_an_entry_for_every_live_replica() {
	let fake = fake_listing(&[
		container("proj-web-1", "proj", "running", ""),
		container("proj-web-2", "proj", "running", ""),
		container("proj-web-3", "proj", "running", ""),
	]);
	assert_eq!(
		entry_names(&fake).await,
		["proj-web-1", "proj-web-2", "proj-web-3"]
	);
}

/// The entries follow the replica index, not the order the listing gives:
/// replica 10 comes after replica 2.
#[tokio::test]
async fn a_rule_lists_its_live_replicas_in_index_order() {
	let fake = fake_listing(&[
		container("proj-web-10", "proj", "running", ""),
		container("proj-web-2", "proj", "running", ""),
		container("proj-web-1", "proj", "running", ""),
	]);
	assert_eq!(
		entry_names(&fake).await,
		["proj-web-1", "proj-web-2", "proj-web-10"]
	);
}

/// A stopped replica gets no entry: a restart or rebuild would start the
/// container the user stopped.
#[tokio::test]
async fn a_rule_has_no_entry_for_a_stopped_replica() {
	let fake = fake_listing(&[
		container("proj-web-1", "proj", "running", ""),
		container("proj-web-2", "proj", "exited", ""),
	]);
	assert_eq!(entry_names(&fake).await, ["proj-web-1"]);
}

/// A service whose replicas all exist and none runs keeps its rule: the entry
/// carries the declared name, not running, so the session still watches it.
#[tokio::test]
async fn a_service_with_only_stopped_replicas_keeps_its_rule() {
	let fake = fake_listing(&[container("proj-web-1", "proj", "exited", "")]);
	let file = crate::parse_str(
		"services:\n  web:\n    image: alpine:latest\n    develop:\n      watch:\n        - path: src\n          action: restart\n",
	)
	.unwrap();
	let entries = engine(&fake)
		.per_replica(template(&file), &file.services["web"])
		.await;
	assert_eq!(entries.len(), 1);
	assert_eq!(entries[0].container_name, "proj-web-1");
	assert!(!entries[0].running);
}

/// A stopped entry acts on the replica that runs when the change is made, not on
/// the one that was stopped when the session started.
#[tokio::test]
async fn a_stopped_entry_acts_on_the_replica_that_runs_when_the_change_is_made() {
	let fake = fake_listing(&[container("proj-web-1", "proj", "running", "")]);
	let file = file(1);
	let mut stopped = template(&file);
	stopped.container_name = "proj-web-1".into();
	stopped.running = false;
	let engine = engine(&fake);
	let listing = engine.project_listing().await;
	let entries = engine.running_entries(&file, &stopped, &listing);
	let names: Vec<_> = entries.iter().map(|e| e.container_name.as_str()).collect();
	assert_eq!(names, ["proj-web-1"]);
	assert!(entries.iter().all(|e| e.running));
}

/// A one-off container of the service, such as one `run` created, is not one
/// of its replicas, even while it runs.
#[tokio::test]
async fn a_rule_has_no_entry_for_a_one_off_container() {
	let fake = fake_listing(&[
		container("proj-web-1", "proj", "running", ""),
		container(
			"proj-web-run-7",
			"proj",
			"running",
			r#","podup.oneoff":"true""#,
		),
	]);
	assert_eq!(entry_names(&fake).await, ["proj-web-1"]);
}

/// A fake for a rebuild whose container listing is `listing`: creates and starts
/// succeed, so what a rebuild recreates is what the requests show.
fn rebuild_fake(listing: String) -> fake_podman::FakePodman {
	fake_podman::start(move |method, target| {
		if method == "GET" && target.contains("/containers/json") {
			(200, listing.clone())
		} else if method == "POST" && target.ends_with("/containers/create") {
			(200, r#"{"Id":"container-1"}"#.to_string())
		} else if (method == "POST" && target.ends_with("/start")) || method == "DELETE" {
			(200, String::new())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	})
}

/// A rebuild leaves a stopped replica as it is, and says in one line which
/// replicas still have the old image.
#[tokio::test]
async fn a_rebuild_names_the_replicas_it_left_with_the_old_image() {
	let listing = format!(
		"[{},{},{}]",
		container("proj-web-1", "proj", "running", ""),
		container("proj-web-2", "proj", "exited", ""),
		container("proj-web-3", "proj", "exited", ""),
	);
	let fake = rebuild_fake(listing);
	let logs = Arc::new(std::sync::Mutex::new(Vec::new()));
	let _guard = tracing::subscriber::set_default(crate::ui::log::capture(logs.clone()));
	tracing::callsite::rebuild_interest_cache();

	engine(&fake).watch_rebuild(&file(3), "web").await.unwrap();

	let text = String::from_utf8(logs.lock().unwrap().clone()).unwrap();
	assert_eq!(text.matches("left with the old image").count(), 1, "{text}");
	assert!(
		text.contains("left with the old image: proj-web-2, proj-web-3"),
		"{text}"
	);
	let seen = fake.requests.lock().unwrap().clone();
	let creates = seen
		.iter()
		.filter(|r| r.ends_with("/containers/create"))
		.count();
	assert_eq!(
		creates, 1,
		"only the running replica is recreated: {seen:?}"
	);
}

/// Every replica stopped: a rebuild recreates none of them, so none is started
/// again, and its warning names all of them.
#[tokio::test]
async fn a_rebuild_with_every_replica_stopped_recreates_none_and_names_them() {
	let listing = format!(
		"[{},{}]",
		container("proj-web-1", "proj", "exited", ""),
		container("proj-web-2", "proj", "exited", ""),
	);
	let fake = rebuild_fake(listing);
	let logs = Arc::new(std::sync::Mutex::new(Vec::new()));
	let _guard = tracing::subscriber::set_default(crate::ui::log::capture(logs.clone()));
	tracing::callsite::rebuild_interest_cache();

	engine(&fake).watch_rebuild(&file(2), "web").await.unwrap();

	let text = String::from_utf8(logs.lock().unwrap().clone()).unwrap();
	assert!(
		text.contains("left with the old image: proj-web-1, proj-web-2"),
		"{text}"
	);
	let seen = fake.requests.lock().unwrap().clone();
	let creates = seen
		.iter()
		.filter(|r| r.ends_with("/containers/create"))
		.count();
	assert_eq!(creates, 0, "no stopped replica is recreated: {seen:?}");
}

/// A listing that cannot be read leaves the rule with the replicas the file
/// declares, so the action still reaches each of them.
#[tokio::test]
async fn a_failed_listing_falls_back_to_the_declared_replicas() {
	let fake = fake_podman::start(|method, target| {
		if method == "GET" && target.contains("/containers/json") {
			(500, r#"{"message":"boom"}"#.to_string())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let file = file(2);
	let names: Vec<String> = engine(&fake)
		.per_replica(template(&file), &file.services["web"])
		.await
		.into_iter()
		.map(|e| e.container_name)
		.collect();
	assert_eq!(names, ["proj-web-1", "proj-web-2"]);
}

/// A fake whose container listing is `[]`, so no replica of any service runs.
fn fake_without_replicas() -> fake_podman::FakePodman {
	fake_podman::start(|method, target| {
		if method == "GET" && target.contains("/containers/json") {
			(200, "[]".to_string())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	})
}

/// A project with a `web` service that has two watch rules over `src`, each
/// with `initial_sync`, and the base directory that holds `src`.
fn two_initial_rules(dir: &tempfile::TempDir) -> (PathBuf, crate::compose::types::ComposeFile) {
	let base = dir.path().canonicalize().unwrap();
	fs::create_dir(base.join("src")).unwrap();
	let file = crate::parse_str(
		"services:\n  web:\n    image: alpine:latest\n    develop:\n      watch:\n        - path: src\n          action: sync\n          target: /app\n          initial_sync: true\n        - path: src\n          action: sync\n          target: /srv\n          initial_sync: true\n",
	)
	.unwrap();
	(base, file)
}

/// A start with no running replica says once, for the service, that its initial
/// sync reached no container: two rules of the service give one line.
#[tokio::test]
async fn an_initial_sync_with_no_running_replica_is_named_once_per_service() {
	let dir = tempfile::tempdir().unwrap();
	let (base, file) = two_initial_rules(&dir);
	let fake = fake_without_replicas();
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), base);
	let listing = engine.project_listing().await;
	let entries = engine.rule_entries_of(&file, &listing).await.unwrap();
	let logs = Arc::new(std::sync::Mutex::new(Vec::new()));
	let _guard = tracing::subscriber::set_default(crate::ui::log::capture(logs.clone()));
	tracing::callsite::rebuild_interest_cache();

	engine
		.sync_all_with(&entries, &mut HashSet::new(), INITIAL_SYNC, &listing)
		.await;

	let text = String::from_utf8(logs.lock().unwrap().clone()).unwrap();
	assert_eq!(text.matches("no replica is running").count(), 1, "{text}");
}

/// A start reads the containers of the project once, for all of its rules.
#[tokio::test]
async fn a_start_reads_the_containers_once_for_all_its_rules() {
	let dir = tempfile::tempdir().unwrap();
	let (base, file) = two_initial_rules(&dir);
	let fake = fake_without_replicas();
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), base);
	let listing = engine.project_listing().await;
	let entries = engine.rule_entries_of(&file, &listing).await.unwrap();
	engine
		.sync_all_with(&entries, &mut HashSet::new(), INITIAL_SYNC, &listing)
		.await;

	let seen = fake.requests.lock().unwrap().clone();
	let reads = seen
		.iter()
		.filter(|r| r.contains("/containers/json"))
		.count();
	assert_eq!(reads, 1, "{seen:?}");
}

/// A batch of changes reads the containers once, not once for each changed path
/// that reaches a service with no running replica.
#[tokio::test]
async fn a_batch_reads_the_containers_once_for_its_paths() {
	let dir = tempfile::tempdir().unwrap();
	let (base, _) = two_initial_rules(&dir);
	let src = base.join("src");
	fs::write(src.join("a.txt"), b"a").unwrap();
	fs::write(src.join("b.txt"), b"b").unwrap();
	let file = crate::parse_str(
		"services:\n  web:\n    image: alpine:latest\n    develop:\n      watch:\n        - path: src\n          action: sync\n          target: /app\n",
	)
	.unwrap();
	let fake = fake_without_replicas();
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), base);
	let listing = engine.project_listing().await;
	let rules = engine.rule_entries_of(&file, &listing).await.unwrap();
	fake.requests.lock().unwrap().clear();

	let paths = [src.join("a.txt"), src.join("b.txt")];
	let mut state = WatchState {
		ensured: HashSet::new(),
		legacy_ignored_warned: HashSet::new(),
		legacy_included_warned: HashSet::new(),
		link_skip_warned: HashSet::new(),
		lock_per_action: false,
	};
	let mut done = HashSet::new();
	engine
		.dispatch_batch(&file, &paths, &rules, &mut state, &mut done)
		.await;

	let seen = fake.requests.lock().unwrap().clone();
	let reads = seen
		.iter()
		.filter(|r| r.contains("/containers/json"))
		.count();
	assert_eq!(reads, 1, "{seen:?}");
}

/// A rebuild that fails at one replica names that replica, and the replicas the
/// walk did not reach, as left with the old image.
#[tokio::test]
async fn a_failed_rebuild_names_the_replica_that_failed_and_those_after_it() {
	let listing = format!(
		"[{},{},{}]",
		container("proj-web-1", "proj", "running", ""),
		container("proj-web-2", "proj", "running", ""),
		container("proj-web-3", "proj", "running", ""),
	);
	let fake = fake_podman::start(move |method, target| {
		if method == "GET" && target.contains("/containers/json") {
			(200, listing.clone())
		} else if method == "POST" && target.ends_with("/containers/create") {
			(500, r#"{"message":"create refused"}"#.to_string())
		} else if method == "DELETE" {
			(200, String::new())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let logs = Arc::new(std::sync::Mutex::new(Vec::new()));
	let _guard = tracing::subscriber::set_default(crate::ui::log::capture(logs.clone()));
	tracing::callsite::rebuild_interest_cache();

	assert!(engine(&fake).watch_rebuild(&file(3), "web").await.is_err());

	let text = String::from_utf8(logs.lock().unwrap().clone()).unwrap();
	assert!(
		text.contains(
			"the rebuild of proj-web-1 failed; left with the old image: proj-web-1, proj-web-2, proj-web-3"
		),
		"{text}"
	);
}
