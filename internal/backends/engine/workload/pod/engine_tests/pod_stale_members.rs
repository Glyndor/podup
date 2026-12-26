//! A stale pod takes a replica that a scale down removes along with it, and a
//! failed listing of its members stops the run before anything is removed.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use crate::compose::parse_str;
use crate::engine::fake_podman;

use super::{engine_for, route};

const TWO_SERVICES_POD: &str =
	"x-podman-pod: true\nservices:\n  web:\n    image: nginx\n  db:\n    image: postgres\n";

/// The project's containers as the daemon lists them: one per name, each a
/// member of the pod `proj` and carrying a config hash the file does not give.
fn members(names: &[&str]) -> String {
	let entries: Vec<String> = names
		.iter()
		.map(|name| {
			format!(
				r#"{{"Id":"id-{name}","PodName":"proj","Names":["/{name}"],"Image":"img","ImageID":"sha256:0000000000000000000000000000000000000000000000000000000000000000","Status":"","State":"running","Ports":[],"Labels":{{"podup.project":"proj","podup.service":"web","podup.config-hash":"old"}}}}"#
			)
		})
		.collect();
	format!("[{}]", entries.join(","))
}

fn pod_deleted(requests: &[String]) -> bool {
	requests
		.iter()
		.any(|r| r.starts_with("DELETE") && r.contains("/pods/proj"))
}

/// A stale pod that holds `proj-web-1` and `proj-web-2`, under a file that
/// scales `web` down to `scale` replicas.
fn stale_replicas(scale: u32) -> String {
	format!("x-podman-pod: true\nservices:\n  web:\n    image: nginx\n    scale: {scale}\n")
}

/// Both replicas are members of the stale pod, and the file keeps one. The
/// second one goes with the pod, as a scale down removes it, and only the
/// replica the file keeps is created again.
#[tokio::test]
#[cfg(unix)]
async fn a_second_replica_scaled_down_to_one_goes_with_the_stale_pod() {
	let file = parse_str(&stale_replicas(1)).unwrap();
	let project = members(&["proj-web-1", "proj-web-2"]);
	let fake = fake_podman::start(move |method, target| {
		if method == "GET" && target.contains("/containers/json") {
			return (200, project.clone());
		}
		route(method, target, Some("wrong-hash"))
	});
	engine_for(&fake, "proj")
		.up(&file)
		.await
		.expect("the surplus replica goes with the pod");
	let requests = fake.requests.lock().unwrap().clone();
	assert!(pod_deleted(&requests), "requests: {requests:?}");
	let bodies: Vec<String> = fake
		.bodies
		.lock()
		.unwrap()
		.iter()
		.map(|b| String::from_utf8_lossy(b).into_owned())
		.collect();
	assert!(
		bodies.iter().any(|b| b.contains("proj-web-1")),
		"the kept replica is created again; bodies: {bodies:?}"
	);
	assert!(
		!bodies.iter().any(|b| b.contains("proj-web-2")),
		"the surplus replica is created again; bodies: {bodies:?}"
	);
}

/// Control: when the file keeps both replicas, the stale pod is replaced.
#[tokio::test]
#[cfg(unix)]
async fn a_stale_pod_whose_replicas_the_file_keeps_is_replaced() {
	let file = parse_str(&stale_replicas(2)).unwrap();
	let project = members(&["proj-web-1", "proj-web-2"]);
	let fake = fake_podman::start(move |method, target| {
		if method == "GET" && target.contains("/containers/json") {
			return (200, project.clone());
		}
		route(method, target, Some("wrong-hash"))
	});
	engine_for(&fake, "proj")
		.up(&file)
		.await
		.expect("both replicas are created again");
	let requests = fake.requests.lock().unwrap().clone();
	assert!(pod_deleted(&requests), "requests: {requests:?}");
}

/// A listing that answers 500 is an error, and the pod is not deleted.
#[tokio::test]
#[cfg(unix)]
async fn a_failed_member_listing_refuses_the_stale_pod_and_deletes_nothing() {
	let file = parse_str(&stale_replicas(1)).unwrap();
	let deleted_now = Arc::new(AtomicBool::new(false));
	let flag = deleted_now.clone();
	let fake = fake_podman::start(move |method, target| {
		if method == "DELETE" && target.contains("/pods/proj") {
			flag.store(true, Ordering::SeqCst);
			return (200, String::new());
		}
		if method == "GET" && target.contains("/containers/json") {
			return (500, r#"{"message":"listing failed"}"#.to_string());
		}
		route(method, target, Some("wrong-hash"))
	});
	engine_for(&fake, "proj")
		.up(&file)
		.await
		.expect_err("a listing that fails must fail the run");
	assert!(
		!deleted_now.load(Ordering::SeqCst),
		"the pod was deleted after a failed listing"
	);
}

/// A stale pod of a service scaled to zero goes with the pod, and no replica of
/// that service is created again.
#[tokio::test]
#[cfg(unix)]
async fn a_stale_pod_of_a_service_scaled_to_zero_goes_and_no_replica_is_created() {
	let file = parse_str(&stale_replicas(0)).unwrap();
	let project = members(&["proj-web-1", "proj-web-2"]);
	let fake = fake_podman::start(move |method, target| {
		if method == "GET" && target.contains("/containers/json") {
			return (200, project.clone());
		}
		route(method, target, Some("wrong-hash"))
	});
	engine_for(&fake, "proj")
		.up(&file)
		.await
		.expect("the stale pod goes with its replicas");
	let requests = fake.requests.lock().unwrap().clone();
	assert!(pod_deleted(&requests), "requests: {requests:?}");
	let bodies: Vec<String> = fake
		.bodies
		.lock()
		.unwrap()
		.iter()
		.map(|b| String::from_utf8_lossy(b).into_owned())
		.collect();
	assert!(
		!bodies
			.iter()
			.any(|b| b.contains("proj-web-1") || b.contains("proj-web-2")),
		"a replica is created again; bodies: {bodies:?}"
	);
}

/// One container of the project as the daemon lists it, a member of the pod `proj`,
/// for `service`, under a config hash the file does not give.
fn member(name: &str, service: &str) -> String {
	format!(
		r#"{{"Id":"id-{name}","PodName":"proj","Names":["/{name}"],"Image":"img","ImageID":"sha256:0000000000000000000000000000000000000000000000000000000000000000","Status":"","State":"running","Ports":[],"Labels":{{"podup.project":"proj","podup.service":"{service}","podup.config-hash":"old"}}}}"#
	)
}

/// The bodies of the requests the fake daemon received, as text.
fn bodies_of(fake: &fake_podman::FakePodman) -> Vec<String> {
	fake.bodies
		.lock()
		.unwrap()
		.iter()
		.map(|b| String::from_utf8_lossy(b).into_owned())
		.collect()
}

/// The pod holds one replica and the file keeps two: the pod is deleted, and each of
/// the two replicas is created again, not only the one the pod held.
#[tokio::test]
#[cfg(unix)]
async fn a_stale_pod_holding_one_replica_is_replaced_by_every_replica_the_file_keeps() {
	let file = parse_str(&stale_replicas(2)).unwrap();
	let project = format!("[{}]", member("proj-web-1", "web"));
	let fake = fake_podman::start(move |method, target| {
		if method == "GET" && target.contains("/containers/json") {
			return (200, project.clone());
		}
		route(method, target, Some("wrong-hash"))
	});
	engine_for(&fake, "proj")
		.up(&file)
		.await
		.expect("both replicas are created again");
	let requests = fake.requests.lock().unwrap().clone();
	assert!(pod_deleted(&requests), "requests: {requests:?}");
	let bodies = bodies_of(&fake);
	for name in ["proj-web-1", "proj-web-2"] {
		assert!(
			bodies.iter().any(|b| b.contains(name)),
			"{name} is created again; bodies: {bodies:?}"
		);
	}
}

/// A project with no pod and no container is created new under `--no-recreate`: the
/// pod and both services' containers are created and nothing is refused.
#[tokio::test]
#[cfg(unix)]
async fn no_recreate_creates_a_project_that_has_no_pod_yet() {
	let file = parse_str(TWO_SERVICES_POD).unwrap();
	let fake = fake_podman::start(|method, target| route(method, target, None));
	engine_for(&fake, "proj")
		.up_with_options(&file, false, &[], &[], true, false, false, false)
		.await
		.expect("a project with no pod is created, not refused");
	let requests = fake.requests.lock().unwrap().clone();
	assert!(
		requests
			.iter()
			.any(|r| r.starts_with("POST") && r.contains("/pods/create")),
		"requests: {requests:?}"
	);
	let creates = requests
		.iter()
		.filter(|r| r.starts_with("POST") && r.contains("/containers/create"))
		.count();
	assert_eq!(creates, 2, "requests: {requests:?}");
}

/// A stale pod that holds an orphan of the file, once `--remove-orphans` has removed
/// that orphan: the pod is replaced, and the orphan is not created again.
#[tokio::test]
#[cfg(unix)]
async fn a_stale_pod_with_an_orphan_is_replaced_once_the_orphan_is_removed_first() {
	let file = parse_str(&stale_replicas(1)).unwrap();
	let removed = Arc::new(AtomicBool::new(false));
	let flag = removed.clone();
	let fake = fake_podman::start(move |method, target| {
		if method == "DELETE" && target.contains("/containers/proj-cache-1") {
			flag.store(true, Ordering::SeqCst);
			return (200, String::new());
		}
		if method == "GET" && target.contains("/containers/json") {
			let mut entries = vec![member("proj-web-1", "web")];
			if !flag.load(Ordering::SeqCst) {
				entries.push(member("proj-cache-1", "cache"));
			}
			return (200, format!("[{}]", entries.join(",")));
		}
		route(method, target, Some("wrong-hash"))
	});
	let engine = engine_for(&fake, "proj");
	engine
		.remove_orphans(&file)
		.await
		.expect("the orphan is removed");
	engine
		.up(&file)
		.await
		.expect("with the orphan gone, the stale pod is replaced");
	let requests = fake.requests.lock().unwrap().clone();
	assert!(pod_deleted(&requests), "requests: {requests:?}");
	let bodies = bodies_of(&fake);
	assert!(
		!bodies.iter().any(|b| b.contains("proj-cache")),
		"the orphan is created again; bodies: {bodies:?}"
	);
}

/// A pod of the project's name that another project labelled is refused, with that
/// project named, and neither deleted nor created over.
#[tokio::test]
#[cfg(unix)]
async fn a_pod_labelled_for_another_project_is_refused_and_not_replaced() {
	let file = parse_str(TWO_SERVICES_POD).unwrap();
	let fake = fake_podman::start(|method, target| {
		if method == "GET" && target.contains("/pods/proj/json") {
			(
				200,
				r#"{"Name":"proj","Labels":{"podup.project":"other","podup.pod-config-hash":"x"},"NumContainers":0}"#
					.to_string(),
			)
		} else {
			route(method, target, None)
		}
	});
	let err = engine_for(&fake, "proj")
		.up(&file)
		.await
		.expect_err("a pod of another project is not replaced");
	assert!(err.to_string().contains("other"), "{err}");
	let requests = fake.requests.lock().unwrap().clone();
	assert!(!pod_deleted(&requests), "requests: {requests:?}");
	assert!(
		!requests
			.iter()
			.any(|r| r.starts_with("POST") && r.contains("/pods/create")),
		"requests: {requests:?}"
	);
}

/// A pod labelled for this project with an empty hash label is refused as a pod with
/// no hash label is, and it is not force-deleted.
#[tokio::test]
#[cfg(unix)]
async fn a_pod_with_an_empty_hash_label_is_refused_and_not_removed() {
	let file = parse_str(TWO_SERVICES_POD).unwrap();
	let fake = fake_podman::start(|method, target| {
		if method == "GET" && target.contains("/pods/proj/json") {
			(
				200,
				r#"{"Name":"proj","Labels":{"podup.project":"proj","podup.pod-config-hash":""},"NumContainers":0}"#
					.to_string(),
			)
		} else {
			route(method, target, None)
		}
	});
	let err = engine_for(&fake, "proj")
		.up(&file)
		.await
		.expect_err("a pod with an empty hash is not replaced");
	assert!(err.to_string().contains("carries no"), "{err}");
	let requests = fake.requests.lock().unwrap().clone();
	assert!(!pod_deleted(&requests), "requests: {requests:?}");
}
