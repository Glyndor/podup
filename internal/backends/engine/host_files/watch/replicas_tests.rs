//! A watch rule acts on every replica of its service, not only the first.

use std::path::PathBuf;
use std::sync::Arc;

use crate::engine::fake_podman;
use crate::engine::Engine;

use super::super::placement::RuleShape;
use super::super::RuleEntry;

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
	let entries = engine(&fake).running_entries(&file, &stopped).await;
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

/// No running replica, and then a failed listing of all of them: the rule still
/// has the declared replicas, not an empty list.
#[tokio::test]
async fn an_empty_running_listing_then_a_failed_one_falls_back_to_the_declared_replicas() {
	let listings = std::sync::atomic::AtomicUsize::new(0);
	let fake = fake_podman::start(move |method, target| {
		if method == "GET" && target.contains("/containers/json") {
			if listings.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
				(200, "[]".to_string())
			} else {
				(500, r#"{"message":"boom"}"#.to_string())
			}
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
