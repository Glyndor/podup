//! What `up` does with the project's pod before it creates anything: a stale pod
//! that holds a container this run does not create is refused before the
//! networks and volumes are made, and a pod removed because `x-podman-pod` is off
//! is removed before its service is created again.

use crate::compose::normalize_default_network;
use crate::engine::fake_podman::{self, FakePodman};
use crate::engine::Engine;
use crate::error::ComposeError;

/// The pod of the project, made from another configuration.
const STALE_POD: &str = r#"{"Name":"proj","Labels":{"podup.project":"proj","podup.pod-config-hash":"other"},"NumContainers":1}"#;

/// One container of the project in the pod, for the service `old` that the file
/// does not define.
const OLD_CONTAINER: &str = r#"[{"Id":"old1","Names":["/proj-old-1"],"State":"running","PodName":"proj","Labels":{"podup.project":"proj","podup.service":"old","podup.config-hash":"h","podup.pod-name":"proj"}}]"#;

/// One container of the project in the pod, for the service `web` the file defines.
const WEB_CONTAINER: &str = r#"[{"Id":"web1","Names":["/proj-web-1"],"State":"running","PodName":"proj","Labels":{"podup.project":"proj","podup.service":"web","podup.config-hash":"h","podup.pod-name":"proj"}}]"#;

/// A fake daemon with the project's pod and the containers `listing` names.
fn fake(pod: &'static str, listing: &'static str) -> FakePodman {
	fake_podman::start(move |method, target| {
		if method == "GET" && target.contains("/pods/proj/json") {
			(200, pod.to_string())
		} else if method == "GET" && target.contains("/containers/json") {
			(200, listing.to_string())
		} else if method == "GET" {
			(404, r#"{"message":"no such object"}"#.to_string())
		} else {
			(200, "{}".to_string())
		}
	})
}

/// Run `up` of every service in `yaml` on the fake, and return its result and the
/// requests that would have changed something.
async fn up(fake: &FakePodman, yaml: &str) -> (Result<(), ComposeError>, Vec<String>) {
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let mut file = crate::parse_str(yaml).expect("fixture must parse");
	normalize_default_network(&mut file);
	let result = engine
		.up_with_options(&file, false, &[], &[], false, false, false, false)
		.await;
	let changes = fake
		.requests
		.lock()
		.unwrap()
		.iter()
		.filter(|r| !r.starts_with("GET"))
		.cloned()
		.collect();
	(result, changes)
}

const POD_FILE: &str = "x-podman-pod: true
networks:
  net:
volumes:
  data:
services:
  web:
    image: alpine
    networks: [net]
    volumes: ['data:/data']
";

/// A stale pod that holds a container the run does not create is refused, and the
/// refusal names the flag that brings that service back. Nothing is created first.
#[tokio::test]
async fn a_stale_pod_with_a_container_left_behind_is_refused_before_anything_is_created() {
	let fake = fake(STALE_POD, OLD_CONTAINER);
	let (result, changes) = up(&fake, POD_FILE).await;
	let err = result.expect_err("the stale pod must refuse the run");
	let text = err.to_string();
	assert!(
		text.contains("run `podup up -d --remove-orphans` to apply the change"),
		"{text}"
	);
	assert!(
		!changes
			.iter()
			.any(|r| r.contains("/networks/create") || r.contains("/volumes/create")),
		"a network or volume was created before the refusal: {changes:?}"
	);
}

/// With `x-podman-pod` off, a stale pod that holds the service's container is
/// removed, and the service's container is created again after the removal.
#[tokio::test]
async fn a_pod_removed_for_x_podman_pod_off_is_removed_before_its_service_is_created_again() {
	let fake = fake(STALE_POD, WEB_CONTAINER);
	let file = "services:\n  web:\n    image: alpine\n";
	let (result, changes) = up(&fake, file).await;
	result.expect("web is created again, so the removal is allowed");
	let removed = changes
		.iter()
		.position(|r| r.starts_with("DELETE ") && r.contains("/pods/proj"))
		.unwrap_or_else(|| panic!("the pod was not removed: {changes:?}"));
	let created = changes
		.iter()
		.position(|r| r.contains("/containers/create"))
		.unwrap_or_else(|| panic!("web was not created again: {changes:?}"));
	assert!(removed < created, "{changes:?}");
}
