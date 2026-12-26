use super::tests::{existing, fake, member, set, PLAIN, STALE_POD};
use crate::engine::fake_podman;
use crate::engine::lifecycle::ExistingContainer;
use crate::engine::Engine;
use crate::error::ComposeError;

/// A fake that lists one one-off container of the project, `proj-run-123`, in
/// the given state. Nothing else is found.
fn fake_with_run_container(state: &'static str) -> fake_podman::FakePodman {
	let listing = format!(
		r#"[{{"Id":"run1","Names":["/proj-run-123"],"State":"{state}","Labels":{{"podup.config-hash":"h","podup.service":"web","podup.oneoff":"true"}}}}]"#
	);
	fake_podman::start(move |method, target| {
		if method == "GET" && target.contains("/containers/json") {
			(200, listing.clone())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	})
}

/// A one-off container of `podup run` in the project's pod.
fn run_container(service: &str) -> ExistingContainer {
	ExistingContainer {
		oneoff: true,
		..member(Some(service), "proj")
	}
}

#[tokio::test]
async fn a_running_run_container_in_the_pod_refuses_its_removal_before_anything_is_taken() {
	let fake = fake_with_run_container("running");
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let file = crate::parse_str(PLAIN).unwrap();
	let containers = existing(vec![
		("proj-web-1", member(Some("web"), "proj")),
		("proj-run-123", run_container("web")),
	]);
	let err = engine
		.guard_pod_removal(&file, &set(&["web"]), &containers, false)
		.await
		.expect_err("a running one-off container in the pod must refuse the removal");
	let text = err.to_string();
	assert!(
		text.contains("proj-run-123")
			&& text.contains("is running in it")
			&& text.contains("stop it or wait for it"),
		"{text}"
	);
	assert!(engine.pod_handover.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_paused_run_container_in_the_pod_refuses_its_removal_like_a_running_one() {
	let fake = fake_with_run_container("paused");
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let file = crate::parse_str(PLAIN).unwrap();
	let containers = existing(vec![
		("proj-web-1", member(Some("web"), "proj")),
		("proj-run-123", run_container("web")),
	]);
	let err = engine
		.guard_pod_removal(&file, &set(&["web"]), &containers, false)
		.await
		.expect_err("a paused one-off container is alive and must refuse the removal");
	let text = err.to_string();
	assert!(
		text.contains("proj-run-123") && text.contains("is paused in it"),
		"{text}"
	);
	assert!(engine.pod_handover.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_stopped_run_container_in_the_pod_goes_with_the_pod() {
	let fake = fake_with_run_container("exited");
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let file = crate::parse_str(PLAIN).unwrap();
	let containers = existing(vec![
		("proj-web-1", member(Some("web"), "proj")),
		("proj-run-123", run_container("web")),
	]);
	let removes = engine
		.guard_pod_removal(&file, &set(&["web"]), &containers, false)
		.await
		.expect("a stopped one-off container does not refuse the removal");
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

/// A replica past the count the file asks for is removed with the stale pod, as a
/// scale down removes it; a scale down keeps the data volumes, so the volumes of
/// that replica are named in the notice as those of the replica the file keeps.
#[tokio::test]
async fn a_surplus_replica_of_a_stale_pod_is_named_with_its_volumes() {
	let fake = fake();
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let file = crate::parse_str(PLAIN).unwrap();
	let containers = existing(vec![
		("proj-web-1", member(Some("web"), "proj")),
		("proj-web-2", member(Some("web"), "proj")),
	]);
	engine
		.guard_stale_pod(&file, &[], &set(&["web"]), &containers, false)
		.await
		.expect("web is created again, so the stale pod is replaced");
	let mut keys: Vec<String> = engine
		.pod_handover
		.lock()
		.unwrap()
		.keys()
		.cloned()
		.collect();
	keys.sort();
	assert_eq!(
		keys,
		vec!["proj-web-1".to_string(), "proj-web-2".to_string()]
	);
}

/// A stale pod that holds a container of another project: the run is refused
/// before anything is removed, and the refusal names that container.
#[tokio::test]
async fn a_stale_pod_holding_another_projects_container_is_refused_before_anything_is_removed() {
	let fake = fake_podman::start(|method, target| {
		if method == "GET" && target.contains("/pods/proj/json") {
			(200, STALE_POD.to_string())
		} else if method == "GET" && target.contains("pod%22") {
			(
				200,
				r#"[{"Id":"o1","Names":["/proj-other-1"],"State":"running","Labels":{"podup.project":"other"},"PodName":"proj"}]"#
					.to_string(),
			)
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let file = crate::parse_str(PLAIN).unwrap();
	let containers = existing(vec![("proj-web-1", member(Some("web"), "proj"))]);
	let err = engine
		.guard_stale_pod(&file, &[], &set(&["web"]), &containers, false)
		.await
		.expect_err("a pod holding another project's container must be refused");
	assert!(err.to_string().contains("proj-other-1"), "{err}");
	let requests = fake.requests.lock().unwrap().clone();
	assert!(
		!requests.iter().any(|r| r.starts_with("DELETE ")),
		"{requests:?}"
	);
}

/// A container of this project in the pod that the run's listing does not hold
/// (here, one with no config hash) is not removed unnamed: the removal is refused
/// and the refusal names it.
#[tokio::test]
async fn a_project_container_the_listing_misses_is_named_and_the_pod_is_kept() {
	let fake = fake_podman::start(|method, target| {
		if method == "GET" && target.contains("pod%22") {
			(
				200,
				r#"[{"Id":"w1","Names":["/proj-web-1"],"State":"running","Labels":{"podup.project":"proj","podup.service":"web","podup.config-hash":"h"},"PodName":"proj"},{"Id":"d1","Names":["/proj-db-1"],"State":"running","Labels":{"podup.project":"proj","podup.service":"db"},"PodName":"proj"}]"#
					.to_string(),
			)
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let file = crate::parse_str(PLAIN).unwrap();
	let containers = existing(vec![("proj-web-1", member(Some("web"), "proj"))]);
	let err = engine
		.guard_pod_removal(&file, &set(&["web"]), &containers, false)
		.await
		.expect_err("a project container the listing misses must refuse the removal");
	assert!(err.to_string().contains("proj-db-1"), "{err}");
	assert!(engine.pod_handover.lock().unwrap().is_empty());
}

/// A stale pod that `--no-recreate` keeps: the refusal says the containers stay
/// as they are, names the command that applies the change, and records nothing.
#[tokio::test]
async fn a_stale_pod_kept_by_no_recreate_is_refused_with_the_command_to_apply() {
	let fake = fake();
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let file = crate::parse_str(PLAIN).unwrap();
	let containers = existing(vec![("proj-web-1", member(Some("web"), "proj"))]);
	let err = engine
		.guard_stale_pod(&file, &[], &set(&["web"]), &containers, true)
		.await
		.expect_err("--no-recreate cannot replace a stale pod");
	assert!(
		matches!(err, ComposeError::Unsupported(_)),
		"expected the refusal, got {err:?}"
	);
	let text = err.to_string();
	assert!(
		text.contains("was made from another configuration")
			&& text.contains("keeps the containers as they are")
			&& text.contains("run `podup up -d` to apply the change"),
		"{text}"
	);
	assert!(engine.pod_handover.lock().unwrap().is_empty());
	assert!(
		!fake
			.requests
			.lock()
			.unwrap()
			.iter()
			.any(|r| r.starts_with("DELETE ")),
		"the pod must not be removed"
	);
}

/// `run` does not replace a stale pod, because that would take the other
/// services' containers with it: the refusal says so.
#[tokio::test]
async fn run_refuses_a_stale_pod_because_it_does_not_replace_it() {
	let fake = fake();
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let file = crate::parse_str(PLAIN).unwrap();
	let err = engine
		.refuse_stale_pod(&file, &[])
		.await
		.expect_err("a stale pod is not replaced by run");
	assert!(err.to_string().contains("run does not replace it"), "{err}");
}

/// A pod whose recorded hash is the desired one is current: the guard passes it
/// whatever its members are, and records no handover.
#[tokio::test]
async fn a_current_pod_is_left_alone_whatever_its_members_are() {
	let file = crate::parse_str(PLAIN).unwrap();
	let desired = crate::engine::pod::pod_config_hash(&[], &file, "proj");
	let pod = format!(
		r#"{{"Name":"proj","Labels":{{"podup.project":"proj","podup.pod-config-hash":"{desired}"}},"NumContainers":2}}"#
	);
	let fake = fake_podman::start(move |method, target| {
		if method == "GET" && target.ends_with("/pods/proj/json") {
			(200, pod.clone())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let containers = existing(vec![
		("proj-web-1", member(Some("web"), "proj")),
		("proj-db-1", member(Some("db"), "proj")),
	]);
	engine
		.guard_stale_pod(&file, &[], &set(&["web"]), &containers, false)
		.await
		.expect("a current pod is not replaced, so db's absence does not refuse");
	assert!(engine.pod_handover.lock().unwrap().is_empty());
}

/// A removal of the pod with no project container in it has nothing to take:
/// the guard answers that the pod is not removed, and no request removes it.
#[tokio::test]
async fn a_pod_removal_with_no_project_container_in_the_pod_removes_nothing() {
	let fake = fake();
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let file = crate::parse_str(PLAIN).unwrap();
	let containers = existing(vec![("proj-tools-1", member(Some("tools"), ""))]);
	let removes = engine
		.guard_pod_removal(&file, &set(&["web"]), &containers, false)
		.await
		.expect("no member in the pod is not an error");
	assert!(!removes, "the pod holds no project container and is kept");
	assert!(engine.pod_handover.lock().unwrap().is_empty());
	assert!(
		!fake
			.requests
			.lock()
			.unwrap()
			.iter()
			.any(|r| r.starts_with("DELETE ")),
		"nothing may be removed"
	);
}

/// A member whose volumes cannot be read fails the removal with the daemon's
/// error: the pod stays, and nothing is handed over.
#[tokio::test]
async fn a_member_whose_volumes_cannot_be_read_keeps_the_pod() {
	let fake = fake_podman::start(|method, target| {
		if method == "GET" && target.ends_with("/containers/proj-web-1/json") {
			(500, r#"{"message":"boom"}"#.to_string())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let file = crate::parse_str(PLAIN).unwrap();
	let containers = existing(vec![("proj-web-1", member(Some("web"), "proj"))]);
	let err = engine
		.guard_pod_removal(&file, &set(&["web"]), &containers, false)
		.await
		.expect_err("a failed read of a member's volumes fails the removal");
	assert!(matches!(err, ComposeError::Podman(_)), "{err:?}");
	assert!(engine.pod_handover.lock().unwrap().is_empty());
	assert!(
		!fake
			.requests
			.lock()
			.unwrap()
			.iter()
			.any(|r| r.starts_with("DELETE ")),
		"the pod must not be removed"
	);
}

/// A staging twin of a replica the file no longer asks for is a surplus: it goes
/// with the stale pod as a scale down removes it, and its volumes are named under
/// the replica they stand for, as those of a surplus replica are.
#[tokio::test]
async fn a_surplus_staging_twin_of_a_stale_pod_is_named_with_its_volumes() {
	let fake = fake();
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let file = crate::parse_str(PLAIN).unwrap();
	let containers = existing(vec![
		("proj-web-1", member(Some("web"), "proj")),
		("proj-web-2-podup-new", member(Some("web"), "proj")),
	]);
	engine
		.guard_stale_pod(&file, &[], &set(&["web"]), &containers, false)
		.await
		.expect("web is created again, so the stale pod is replaced");
	let mut keys: Vec<String> = engine
		.pod_handover
		.lock()
		.unwrap()
		.keys()
		.cloned()
		.collect();
	keys.sort();
	assert_eq!(
		keys,
		vec!["proj-web-1".to_string(), "proj-web-2".to_string()]
	);
}
