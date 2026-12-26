//! What a removal of the project's pod may take, and what it records for the
//! anonymous volumes of the containers it takes.
//!
//! The pod is removed together with every container in it, so the removal is
//! refused when a container of the pod would not be created again, and the
//! containers it does take have their volumes recorded before it goes.

use std::collections::{HashMap, HashSet};

use crate::engine::fake_podman;
use crate::engine::lifecycle::ExistingContainer;
use crate::engine::Engine;

pub(super) const PLAIN: &str = "services:\n  web:\n    image: nginx\n  db:\n    image: postgres\n  tools:\n    image: busybox\n    profiles: [tools]\n";

pub(super) const STALE_POD: &str = r#"{"Name":"proj","Labels":{"podup.project":"proj","podup.pod-config-hash":"other"},"NumContainers":2}"#;

const LIVE_MOUNTS: &str = r#"{"Name":"proj-web-1","Mounts":[{"Type":"volume","Name":"live-vol","Destination":"/data","RW":true}]}"#;

const STAGE_MOUNTS: &str = r#"{"Name":"proj-web-1-podup-new","Mounts":[{"Type":"volume","Name":"stage-vol","Destination":"/data","RW":true}]}"#;

/// A fake that reports the pod as stale and gives the two web containers a
/// volume each at `/data`. Everything else is not found.
pub(super) fn fake() -> fake_podman::FakePodman {
	fake_podman::start(|method, target| {
		if method == "GET" && target.ends_with("/containers/proj-web-1/json") {
			(200, LIVE_MOUNTS.to_string())
		} else if method == "GET" && target.ends_with("/containers/proj-web-1-podup-new/json") {
			(200, STAGE_MOUNTS.to_string())
		} else if method == "GET" && target.ends_with("/pods/proj/json") {
			(200, STALE_POD.to_string())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	})
}

/// A container of the project: its service, the pod it is in, and no one-off.
pub(super) fn member(service: Option<&str>, pod: &str) -> ExistingContainer {
	ExistingContainer {
		config_hash: Some("h".to_string()),
		image_id: "sha256:x".to_string(),
		service: service.map(str::to_string),
		oneoff: false,
		pod_name: pod.to_string(),
		working_dir: None,
	}
}

pub(super) fn set(names: &[&str]) -> HashSet<String> {
	names.iter().map(|n| n.to_string()).collect()
}

pub(super) fn existing(
	entries: Vec<(&str, ExistingContainer)>,
) -> HashMap<String, ExistingContainer> {
	entries
		.into_iter()
		.map(|(name, container)| (name.to_string(), container))
		.collect()
}

#[tokio::test]
async fn a_pod_member_without_a_service_label_refuses_the_removal() {
	let fake = fake();
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let file = crate::parse_str(PLAIN).unwrap();
	let containers = existing(vec![
		("proj-web-1", member(Some("web"), "proj")),
		("proj-stray", member(None, "proj")),
	]);
	let err = engine
		.guard_pod_removal(&file, &set(&["web"]), &containers, false)
		.await
		.expect_err("a member the run cannot create again must refuse the removal");
	let text = err.to_string();
	assert!(
		text.contains("proj-stray") && text.contains("no service label"),
		"{text}"
	);
}

#[tokio::test]
async fn a_stale_pod_is_replaced_when_only_containers_outside_it_are_left_behind() {
	let fake = fake();
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let file = crate::parse_str(PLAIN).unwrap();
	let containers = existing(vec![
		("proj-web-1", member(Some("web"), "proj")),
		("proj-tools-1", member(Some("tools"), "")),
	]);
	engine
		.guard_stale_pod(&file, &[], &set(&["web"]), &containers, false)
		.await
		.expect("a container outside the pod is not taken with it, so the replacement goes ahead");
}

#[tokio::test]
async fn a_pod_removal_refuses_a_member_the_run_does_not_create() {
	let fake = fake();
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let file = crate::parse_str(PLAIN).unwrap();
	let containers = existing(vec![
		("proj-web-1", member(Some("web"), "proj")),
		("proj-db-1", member(Some("db"), "proj")),
	]);
	let err = engine
		.guard_pod_removal(&file, &set(&["web"]), &containers, false)
		.await
		.expect_err("db is in the pod and this run does not create it");
	let text = err.to_string();
	assert!(
		text.contains("db") && text.contains("x-podman-pod is off"),
		"{text}"
	);
	assert!(engine.pod_handover.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_pod_removal_hands_over_only_the_members_it_takes() {
	let fake = fake();
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let file = crate::parse_str(PLAIN).unwrap();
	let containers = existing(vec![
		("proj-web-1", member(Some("web"), "proj")),
		("proj-tools-1", member(Some("tools"), "")),
	]);
	let removes = engine
		.guard_pod_removal(&file, &set(&["web"]), &containers, false)
		.await
		.expect("web is created again, so the removal is allowed");
	assert!(removes, "the pod holds web and must be removed");
	let mut keys: Vec<String> = engine
		.pod_handover
		.lock()
		.unwrap()
		.keys()
		.cloned()
		.collect();
	keys.sort();
	assert_eq!(keys, vec!["proj-web-1".to_string()]);
}

#[tokio::test]
async fn no_recreate_keeps_the_pod_and_records_nothing() {
	let fake = fake();
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let file = crate::parse_str(PLAIN).unwrap();
	let containers = existing(vec![("proj-web-1", member(Some("web"), "proj"))]);
	let removes = engine
		.guard_pod_removal(&file, &set(&["web"]), &containers, true)
		.await
		.expect("--no-recreate is not an error");
	assert!(!removes, "--no-recreate must keep the pod");
	assert!(engine.pod_handover.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_stale_pod_refusal_names_the_flags_that_bring_every_service_back() {
	let fake = fake();
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let file = crate::parse_str(
		"services:\n  web:\n    image: nginx\n    profiles: [debug, tools]\n  app:\n    image: app\n",
	)
	.unwrap();
	let containers = existing(vec![
		("proj-web-1", member(Some("web"), "proj")),
		("proj-old-1", member(Some("old"), "proj")),
	]);
	let err = engine
		.guard_stale_pod(&file, &[], &set(&["app"]), &containers, false)
		.await
		.expect_err("web and old are not created again by this run");
	let text = err.to_string();
	assert!(
		text.contains(
			"run `podup up -d --profile debug --profile tools --remove-orphans` to apply"
		),
		"{text}"
	);
	assert!(engine.pod_handover.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_staging_twin_is_handed_over_under_the_replica_it_stands_for() {
	let fake = fake();
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let file = crate::parse_str(PLAIN).unwrap();
	let containers = existing(vec![("proj-web-1-podup-new", member(Some("web"), "proj"))]);
	engine
		.guard_pod_removal(&file, &set(&["web"]), &containers, false)
		.await
		.expect("web is created again");
	let handover = engine.pod_handover.lock().unwrap();
	let (service, volumes) = handover
		.get("proj-web-1")
		.expect("the twin is filed under the replica's name");
	assert_eq!(service, "web");
	assert_eq!(volumes["/data"].name, "stage-vol");
	assert!(!handover.contains_key("proj-web-1-podup-new"));
}

#[tokio::test]
async fn with_the_replica_present_its_twin_stays_named_as_left_behind() {
	let fake = fake();
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let file = crate::parse_str(PLAIN).unwrap();
	let containers = existing(vec![
		("proj-web-1", member(Some("web"), "proj")),
		("proj-web-1-podup-new", member(Some("web"), "proj")),
	]);
	engine
		.guard_pod_removal(&file, &set(&["web"]), &containers, false)
		.await
		.expect("web is created again");
	{
		let handover = engine.pod_handover.lock().unwrap();
		assert_eq!(handover["proj-web-1"].1["/data"].name, "live-vol");
		assert_eq!(
			handover["proj-web-1-podup-new"].1["/data"].name,
			"stage-vol"
		);
	}
	let notice = engine
		.pending_volumes_notice()
		.expect("the twin's volumes are still left behind");
	assert!(
		notice.contains("proj-web-1-podup-new") && notice.contains("stage-vol"),
		"{notice}"
	);
}
