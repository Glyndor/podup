//! Whether a container of the project is kept or recreated when the file turns
//! the pod on or off: a container keeps its place only in the pod the file asks
//! for, whatever its config hash says.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use crate::compose::parse_str;
use crate::engine::fake_podman;

use super::{engine_for, route};

const PLAIN: &str = "services:\n  web:\n    image: nginx\n";
const POD: &str = "x-podman-pod: true\nservices:\n  web:\n    image: nginx\n";

/// The config hash `up` gives the `web` service of `yaml`. The engine of these
/// tests uses the temporary directory as its base directory, as `engine_for`
/// does, and the service has no file that the base directory would change.
fn web_hash(yaml: &str) -> String {
	let file = parse_str(yaml).unwrap();
	crate::engine::container::config_hash(
		&file.services["web"],
		&file,
		"proj",
		std::env::temp_dir().as_path(),
		&HashMap::new(),
		&BTreeMap::new(),
	)
	.unwrap()
}

/// The project's one container, `proj-web-1`, as the daemon lists it: carrying
/// `hash`, and a member of the pod `pod`, or of no pod when `pod` is empty.
fn listing(hash: &str, pod: &str) -> String {
	format!(
		r#"[{{"Id":"aaa","Names":["/proj-web-1"],"Image":"nginx","ImageID":"sha256:0000000000000000000000000000000000000000000000000000000000000000","Status":"","State":"running","Ports":[],"Labels":{{"podup.project":"proj","podup.service":"web","podup.config-hash":"{hash}"}},"PodName":"{pod}"}}]"#
	)
}

/// The requests one `up` of `yaml` makes against a daemon whose project holds
/// `project`. The pod does not exist, so `ensure_pod` creates it.
async fn up_requests(yaml: &str, project: String) -> Vec<String> {
	let fake = fake_podman::start(move |method, target| {
		if method == "GET" && target.contains("/containers/json") {
			return (200, project.clone());
		}
		route(method, target, None)
	});
	engine_for(&fake, "proj")
		.up(&parse_str(yaml).unwrap())
		.await
		.expect("up must succeed");
	let requests = fake.requests.lock().unwrap().clone();
	requests
}

fn created(requests: &[String]) -> bool {
	requests
		.iter()
		.any(|r| r.starts_with("POST") && r.contains("/containers/create"))
}

/// A container outside the pod, with the hash the file gives it without
/// `x-podman-pod`, is recreated once the file turns the pod on.
#[tokio::test]
#[cfg(unix)]
async fn turning_the_pod_on_recreates_a_container_that_runs_outside_it() {
	let requests = up_requests(POD, listing(&web_hash(PLAIN), "")).await;
	assert!(
		created(&requests),
		"the container outside the pod must be created again inside it; requests: {requests:?}"
	);
}

/// The same container, under the file without a pod, is kept.
#[tokio::test]
#[cfg(unix)]
async fn a_container_outside_a_pod_with_the_current_hash_is_kept() {
	let requests = up_requests(PLAIN, listing(&web_hash(PLAIN), "")).await;
	assert!(
		!created(&requests),
		"an unchanged container must be kept; requests: {requests:?}"
	);
}

/// A container inside the pod, carrying the hash of the file, is kept when the
/// file keeps the pod on.
#[tokio::test]
#[cfg(unix)]
async fn a_container_in_the_pod_with_the_current_hash_is_kept() {
	let requests = up_requests(POD, listing(&web_hash(POD), "proj")).await;
	assert!(
		!created(&requests),
		"a container in the pod with the current hash must be kept; requests: {requests:?}"
	);
}

/// A container inside the pod is recreated outside it once the file turns the
/// pod off, even though its config hash is the one the file gives it.
#[tokio::test]
#[cfg(unix)]
async fn turning_the_pod_off_recreates_a_container_that_runs_inside_it() {
	let requests = up_requests(PLAIN, listing(&web_hash(PLAIN), "proj")).await;
	assert!(
		created(&requests),
		"the container inside the pod must be created again outside it; requests: {requests:?}"
	);
}

/// The pod still exists when the file turns it off, and it holds the port
/// publications of the member. It is removed before the member is created again
/// outside it, so the publication is not requested twice.
#[tokio::test]
#[cfg(unix)]
async fn turning_the_pod_off_removes_the_pod_before_its_member_is_created_again() {
	let project = listing(&web_hash(PLAIN), "proj");
	let fake = fake_podman::start(move |method, target| {
		if method == "GET" && target.contains("/containers/json") {
			return (200, project.clone());
		}
		route(method, target, Some("wrong-hash"))
	});
	engine_for(&fake, "proj")
		.up(&parse_str(PLAIN).unwrap())
		.await
		.expect("up must succeed");
	let requests = fake.requests.lock().unwrap().clone();
	let removed = requests
		.iter()
		.position(|r| r.starts_with("DELETE") && r.contains("/pods/proj"));
	let created_at = requests
		.iter()
		.position(|r| r.starts_with("POST") && r.contains("/containers/create"));
	assert!(
		matches!((removed, created_at), (Some(d), Some(c)) if d < c),
		"the pod must be removed before the member is created again; requests: {requests:?}"
	);
}

/// A member that the file takes out of the pod is removed with the pod, and the
/// container created outside it gets the anonymous volume the member had.
#[tokio::test]
#[cfg(unix)]
async fn turning_the_pod_off_gives_a_member_its_anonymous_volume_back() {
	let file =
		parse_str("services:\n  web:\n    image: nginx\n    volumes:\n      - /data\n").unwrap();
	let project = listing(&web_hash(PLAIN), "proj");
	let pod_removed = Arc::new(AtomicBool::new(false));
	let flag = pod_removed.clone();
	let fake = fake_podman::start(move |method, target| {
		if method == "DELETE" && target.contains("/pods/proj") {
			flag.store(true, Ordering::SeqCst);
			return (200, String::new());
		}
		if method == "GET" && target.contains("/containers/json") {
			return (200, project.clone());
		}
		if method == "GET" && target.contains("/containers/proj-web-1/json") {
			if flag.load(Ordering::SeqCst) {
				return (404, r#"{"message":"no such container"}"#.to_string());
			}
			return (
				200,
				r#"{"Name":"proj-web-1","Mounts":[{"Type":"volume","Name":"anon-data","Destination":"/data","RW":true}]}"#
					.to_string(),
			);
		}
		route(method, target, Some("wrong-hash"))
	});
	engine_for(&fake, "proj")
		.up(&file)
		.await
		.expect("up must succeed");
	let bodies: Vec<String> = fake
		.bodies
		.lock()
		.unwrap()
		.iter()
		.map(|b| String::from_utf8_lossy(b).into_owned())
		.collect();
	assert!(
		bodies
			.iter()
			.any(|b| b.contains("proj-web-1") && b.contains("anon-data")),
		"the container created outside the pod must name the volume its member had; bodies: {bodies:?}"
	);
}

/// A container whose pod is another pod, though the file keeps the project's pod on
/// and it carries the hash the file gives, is recreated inside the project's pod.
#[tokio::test]
#[cfg(unix)]
async fn a_container_in_another_pod_is_recreated_inside_the_project_pod() {
	let requests = up_requests(POD, listing(&web_hash(POD), "other")).await;
	assert!(
		created(&requests),
		"a container in a foreign pod must be created again in the project's pod; requests: {requests:?}"
	);
}
