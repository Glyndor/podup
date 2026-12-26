//! What a run may do to a pod whose settings changed: the pod is replaced
//! only by a run that also recreates every service that had a container in
//! it, and the anonymous volumes of those containers outlive the pod.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use crate::compose::parse_str;
use crate::engine::fake_podman;

use super::{engine_for, route};

const TWO_SERVICES: &str =
	"x-podman-pod: true\nservices:\n  web:\n    image: nginx\n  db:\n    image: postgres\n";

/// The project's containers as an earlier `up` left them: one per service,
/// carrying a config hash that no longer matches the file.
fn listing(services: &[&str]) -> String {
	let entries: Vec<String> = services
		.iter()
		.map(|service| {
			format!(
				r#"{{"Id":"id-{service}","PodName":"proj","Names":["/proj-{service}-1"],"Image":"img","ImageID":"sha256:0000000000000000000000000000000000000000000000000000000000000000","Status":"","State":"running","Ports":[],"Labels":{{"podup.project":"proj","podup.service":"{service}","podup.config-hash":"old"}}}}"#
			)
		})
		.collect();
	format!("[{}]", entries.join(","))
}

/// A fake daemon whose pod carries a hash the file does not produce, and
/// whose project holds one container per named service.
fn stale_pod_fake(services: &'static [&'static str]) -> fake_podman::FakePodman {
	let project = listing(services);
	fake_podman::start(move |method, target| {
		if method == "GET" && target.contains("/containers/json") {
			return (200, project.clone());
		}
		route(method, target, Some("wrong-hash"))
	})
}

fn pod_deleted(requests: &[String]) -> bool {
	requests
		.iter()
		.any(|r| r.starts_with("DELETE") && r.contains("/pods/proj"))
}

fn changed_anything(requests: &[String]) -> bool {
	requests
		.iter()
		.any(|r| r.starts_with("POST") || r.starts_with("DELETE"))
}

/// A targeted `up` would delete the pod and leave the other service's
/// container gone, so it refuses before it changes anything.
#[tokio::test]
#[cfg(unix)]
async fn a_targeted_up_refuses_a_stale_pod_that_would_leave_a_member_behind() {
	let file = parse_str(TWO_SERVICES).unwrap();
	let fake = stale_pod_fake(&["web", "db"]);
	let engine = engine_for(&fake, "proj");
	let err = engine
		.up_with_options(
			&file,
			false,
			&[],
			&["web".to_string()],
			false,
			false,
			false,
			false,
		)
		.await
		.expect_err("a targeted up must not replace the pod");
	let requests = fake.requests.lock().unwrap().clone();
	assert!(
		err.to_string().contains("podup up -d"),
		"the refusal must name the command that applies the change: {err}"
	);
	assert!(
		!changed_anything(&requests),
		"a refused up must change nothing; requests: {requests:?}"
	);
}

/// `--no-recreate` keeps every running container, so a stale pod it would
/// have to delete is refused even when every service is named.
#[tokio::test]
#[cfg(unix)]
async fn no_recreate_refuses_a_stale_pod() {
	let file = parse_str(TWO_SERVICES).unwrap();
	let fake = stale_pod_fake(&["web", "db"]);
	let engine = engine_for(&fake, "proj");
	let err = engine
		.up_with_options(&file, false, &[], &[], true, false, false, false)
		.await
		.expect_err("--no-recreate must not replace the pod");
	assert!(
		err.to_string().contains("keeps the containers as they are"),
		"the refusal must say what the run does, not blame a flag: {err}"
	);
	let requests = fake.requests.lock().unwrap().clone();
	assert!(
		!changed_anything(&requests),
		"a refused up must change nothing; requests: {requests:?}"
	);
}

/// A container of a service the file no longer defines is an orphan of the
/// pod. A plain `up` does not remove it with the pod, and the refusal names the
/// orphan and the flag that removes it first.
#[tokio::test]
#[cfg(unix)]
async fn a_plain_up_that_would_remove_an_orphan_refuses_a_stale_pod() {
	let file = parse_str(TWO_SERVICES).unwrap();
	let fake = stale_pod_fake(&["web", "db", "cache"]);
	let engine = engine_for(&fake, "proj");
	let err = engine
		.up(&file)
		.await
		.expect_err("a plain up must not remove the orphan with the pod");
	let message = err.to_string();
	assert!(
		message.contains("cache") && message.contains("podup up -d --remove-orphans"),
		"the refusal must name the orphan and the flag: {message}"
	);
	let requests = fake.requests.lock().unwrap().clone();
	assert!(
		!changed_anything(&requests),
		"a refused up must change nothing; requests: {requests:?}"
	);
}

/// `run` creates one container. It refuses a stale pod before it touches a
/// service that is already running in it.
#[tokio::test]
#[cfg(unix)]
async fn run_refuses_a_stale_pod_before_it_removes_anything() {
	let file = parse_str(TWO_SERVICES).unwrap();
	let fake = stale_pod_fake(&["web", "db"]);
	let engine = engine_for(&fake, "proj");
	let options = crate::engine::RunOptions {
		cmd: vec![],
		rm: false,
		detach: true,
		env_overrides: vec![],
		name_override: Some("proj-web-run-1".to_string()),
		service_ports: false,
	};
	engine
		.run(&file, "web", options)
		.await
		.expect_err("run must not replace the pod");
	let requests = fake.requests.lock().unwrap().clone();
	assert!(
		!pod_deleted(&requests),
		"run must not delete the pod; requests: {requests:?}"
	);
	assert!(
		!changed_anything(&requests),
		"a refused run must change nothing; requests: {requests:?}"
	);
}

/// A plain `up` names every service, so the pod is replaced and every member
/// is created again, the database included.
#[tokio::test]
#[cfg(unix)]
async fn a_plain_up_recreates_every_service_the_stale_pod_held() {
	let file = parse_str(TWO_SERVICES).unwrap();
	let fake = stale_pod_fake(&["web", "db"]);
	let engine = engine_for(&fake, "proj");
	engine.up(&file).await.expect("up must succeed");
	let requests = fake.requests.lock().unwrap().clone();
	assert!(pod_deleted(&requests), "requests: {requests:?}");
	let created = requests
		.iter()
		.filter(|r| r.starts_with("POST") && r.contains("/containers/create"))
		.count();
	assert_eq!(
		created, 2,
		"both services must be created again; requests: {requests:?}"
	);
}

/// A targeted `up` may replace the pod when the services it names are every
/// service that had a container in the pod.
#[tokio::test]
#[cfg(unix)]
async fn a_targeted_up_may_replace_a_pod_whose_members_it_all_names() {
	let file = parse_str("x-podman-pod: true\nservices:\n  web:\n    image: nginx\n").unwrap();
	let fake = stale_pod_fake(&["web"]);
	let engine = engine_for(&fake, "proj");
	engine
		.up_with_options(
			&file,
			false,
			&[],
			&["web".to_string()],
			false,
			false,
			false,
			false,
		)
		.await
		.expect("the only member is named, so the pod may be replaced");
	let requests = fake.requests.lock().unwrap().clone();
	assert!(pod_deleted(&requests), "requests: {requests:?}");
}

/// The pod is deleted with its members, so each member's anonymous volume is
/// read first and the replacement is created with that same volume.
#[tokio::test]
#[cfg(unix)]
async fn a_recreated_pod_gives_each_member_its_anonymous_volume_back() {
	let yaml = "x-podman-pod: true\nservices:\n  web:\n    image: nginx\n  db:\n    image: postgres\n    volumes:\n      - /data\n";
	let file = parse_str(yaml).unwrap();
	let pod_deleted_now = Arc::new(AtomicBool::new(false));
	let flag = pod_deleted_now.clone();
	let project = listing(&["web", "db"]);
	let fake = fake_podman::start(move |method, target| {
		if method == "DELETE" && target.contains("/pods/proj") {
			flag.store(true, Ordering::SeqCst);
			return (200, String::new());
		}
		if method == "GET" && target.contains("/containers/json") {
			return (200, project.clone());
		}
		if method == "GET" && target.contains("/containers/proj-db-1/json") {
			if flag.load(Ordering::SeqCst) {
				return (404, r#"{"message":"no such container"}"#.to_string());
			}
			return (
				200,
				r#"{"Name":"proj-db-1","Mounts":[{"Type":"volume","Name":"anon-data","Destination":"/data","RW":true}]}"#
					.to_string(),
			);
		}
		route(method, target, Some("wrong-hash"))
	});
	let engine = engine_for(&fake, "proj");
	engine.up(&file).await.expect("up must succeed");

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
		bodies
			.iter()
			.any(|b| b.contains("proj-db-1") && b.contains("anon-data")),
		"the replacement of db must name the volume its predecessor had at /data; bodies: {bodies:?}"
	);
}

/// When a member's volumes cannot be read, the pod is not deleted.
#[tokio::test]
#[cfg(unix)]
async fn a_member_whose_volumes_cannot_be_read_keeps_the_pod() {
	let file = parse_str(TWO_SERVICES).unwrap();
	let project = listing(&["web", "db"]);
	let fake = fake_podman::start(move |method, target| {
		if method == "GET" && target.contains("/containers/json") {
			return (200, project.clone());
		}
		if method == "GET" && target.contains("/containers/proj-db-1/json") {
			return (500, r#"{"message":"boom"}"#.to_string());
		}
		route(method, target, Some("wrong-hash"))
	});
	let engine = engine_for(&fake, "proj");
	let err = engine
		.up(&file)
		.await
		.expect_err("an unreadable member must fail up");
	assert!(format!("{err}").contains("boom"), "{err}");
	let requests = fake.requests.lock().unwrap().clone();
	assert!(
		!pod_deleted(&requests),
		"nothing may be deleted when a volume cannot be read; requests: {requests:?}"
	);
}

/// The pod on a project with a service behind an inactive profile. A plain up
/// without the profile leaves that service's container behind, so it is refused
/// before it changes anything, and the message names the service.
#[tokio::test]
#[cfg(unix)]
async fn a_plain_up_that_leaves_a_profile_service_behind_refuses_a_stale_pod() {
	let file = parse_str(
		"x-podman-pod: true\nservices:\n  web:\n    image: nginx\n  debug:\n    image: nginx\n    profiles: [dev]\n",
	)
	.unwrap();
	let fake = stale_pod_fake(&["web", "debug"]);
	let engine = engine_for(&fake, "proj");
	let err = engine
		.up(&file)
		.await
		.expect_err("a plain up without the profile must not replace the pod");
	let requests = fake.requests.lock().unwrap().clone();
	assert!(err.to_string().contains("debug"), "{err}");
	assert!(
		err.to_string().contains("podup up -d --profile dev"),
		"the refusal must name the command that starts the service: {err}"
	);
	assert!(
		!changed_anything(&requests),
		"a refused up must change nothing; requests: {requests:?}"
	);
}

/// With the profile active the same stale pod is replaced, and both services
/// are created again.
#[tokio::test]
#[cfg(unix)]
async fn a_plain_up_with_the_profile_active_recreates_every_member() {
	let file = parse_str(
		"x-podman-pod: true\nservices:\n  web:\n    image: nginx\n  debug:\n    image: nginx\n    profiles: [dev]\n",
	)
	.unwrap();
	let fake = stale_pod_fake(&["web", "debug"]);
	let engine = engine_for(&fake, "proj");
	engine
		.up_with_options(
			&file,
			false,
			&["dev".to_string()],
			&[],
			false,
			false,
			false,
			false,
		)
		.await
		.expect("up must succeed");
	let requests = fake.requests.lock().unwrap().clone();
	assert!(pod_deleted(&requests), "requests: {requests:?}");
	let created = requests
		.iter()
		.filter(|r| r.starts_with("POST") && r.contains("/containers/create"))
		.count();
	assert_eq!(
		created, 2,
		"both services must be created again; requests: {requests:?}"
	);
}

/// A refused targeted up creates no network and no volume: the refusal comes
/// before the project's resources are created.
#[tokio::test]
#[cfg(unix)]
async fn a_refused_targeted_up_creates_no_network_or_volume() {
	let file = parse_str(
		"x-podman-pod: true\nservices:\n  web:\n    image: nginx\n    networks: [front]\n    volumes:\n      - data:/data\n  db:\n    image: postgres\nnetworks:\n  front: {}\nvolumes:\n  data: {}\n",
	)
	.unwrap();
	let fake = stale_pod_fake(&["web", "db"]);
	let engine = engine_for(&fake, "proj");
	engine
		.up_with_options(
			&file,
			false,
			&[],
			&["web".to_string()],
			false,
			false,
			false,
			false,
		)
		.await
		.expect_err("a targeted up must not replace the pod");
	let requests = fake.requests.lock().unwrap().clone();
	assert!(
		!requests.iter().any(|r| r.starts_with("POST")
			&& (r.contains("/networks/create") || r.contains("/volumes/create"))),
		"a refused up must create no network or volume; requests: {requests:?}"
	);
	assert!(
		!changed_anything(&requests),
		"a refused up must change nothing; requests: {requests:?}"
	);
}

/// A member whose image declares a `VOLUME`, and whose file names no volume for
/// that path, gives its volume to the replacement at the same destination.
#[tokio::test]
#[cfg(unix)]
async fn an_image_volume_of_a_member_is_given_back_to_its_replacement() {
	let file = parse_str(
		"x-podman-pod: true\nservices:\n  web:\n    image: nginx\n  db:\n    image: postgres\n",
	)
	.unwrap();
	let pod_deleted_now = Arc::new(AtomicBool::new(false));
	let flag = pod_deleted_now.clone();
	let project = listing(&["web", "db"]);
	let fake = fake_podman::start(move |method, target| {
		if method == "DELETE" && target.contains("/pods/proj") {
			flag.store(true, Ordering::SeqCst);
			return (200, String::new());
		}
		if method == "GET" && target.contains("/containers/json") {
			return (200, project.clone());
		}
		if method == "GET" && target.contains("/containers/proj-db-1/json") {
			if flag.load(Ordering::SeqCst) {
				return (404, r#"{"message":"no such container"}"#.to_string());
			}
			return (
				200,
				r#"{"Name":"proj-db-1","Mounts":[{"Type":"volume","Name":"anon-image","Destination":"/var/lib/data","RW":true}]}"#
					.to_string(),
			);
		}
		if method == "GET" && target.contains("postgres") && target.contains("/images/") {
			return (
				200,
				r#"{"Id":"sha256:0000000000000000000000000000000000000000000000000000000000000000","Config":{"Volumes":{"/var/lib/data":{}}}}"#
					.to_string(),
			);
		}
		route(method, target, Some("wrong-hash"))
	});
	engine_for(&fake, "proj")
		.up(&file)
		.await
		.expect("up must succeed");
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
		bodies
			.iter()
			.any(|b| b.contains("proj-db-1") && b.contains("anon-image")),
		"the replacement of db must name the image volume its predecessor had; bodies: {bodies:?}"
	);
}

/// When the replacement of a member cannot be created after the pod was removed,
/// the error is the daemon's own, and the anonymous volume its data is still in
/// stays named, pending, for the warning that follows.
#[tokio::test]
#[cfg(unix)]
async fn a_refused_replacement_after_a_pod_removal_names_the_volume_left_behind() {
	let yaml = "x-podman-pod: true\nservices:\n  web:\n    image: nginx\n  db:\n    image: postgres\n    volumes:\n      - /data\n";
	let file = parse_str(yaml).unwrap();
	let pod_deleted_now = Arc::new(AtomicBool::new(false));
	let flag = pod_deleted_now.clone();
	let project = listing(&["web", "db"]);
	let fake = fake_podman::start(move |method, target| {
		if method == "DELETE" && target.contains("/pods/proj") {
			flag.store(true, Ordering::SeqCst);
			return (200, String::new());
		}
		if method == "GET" && target.contains("/containers/json") {
			return (200, project.clone());
		}
		if method == "GET" && target.contains("/containers/proj-db-1/json") {
			if flag.load(Ordering::SeqCst) {
				return (404, r#"{"message":"no such container"}"#.to_string());
			}
			return (
				200,
				r#"{"Name":"proj-db-1","Mounts":[{"Type":"volume","Name":"anon-data","Destination":"/data","RW":true}]}"#
					.to_string(),
			);
		}
		if method == "POST" && target.contains("/containers/create") {
			return (500, r#"{"message":"refused"}"#.to_string());
		}
		route(method, target, Some("wrong-hash"))
	});
	let engine = engine_for(&fake, "proj");
	let err = engine
		.up(&file)
		.await
		.expect_err("a refused creation must fail up");
	let requests = fake.requests.lock().unwrap().clone();
	assert!(pod_deleted(&requests), "requests: {requests:?}");
	let text = format!("{err}");
	assert!(!text.contains("anon-data"), "{text}");
	let notice = engine
		.pending_volumes_notice()
		.expect("the volume is still left behind");
	assert!(
		notice.contains("db (proj-db-1): /data is in volume anon-data"),
		"{notice}"
	);
	assert!(
		notice.contains("`podman volume inspect anon-data` shows its data"),
		"{notice}"
	);
}

/// A member of the stale pod without a `podup.service` label cannot be created
/// again by any service, so the refusal names it and removes nothing.
#[tokio::test]
#[cfg(unix)]
async fn a_pod_member_without_a_service_label_is_named_by_the_refusal() {
	let file = parse_str(TWO_SERVICES).unwrap();
	let stray = r#"{"Id":"id-stray","PodName":"proj","Names":["/proj-stray"],"Image":"img","ImageID":"sha256:0000000000000000000000000000000000000000000000000000000000000000","Status":"","State":"running","Ports":[],"Labels":{"podup.project":"proj","podup.config-hash":"old"}}"#;
	let project = format!("{},{stray}]", listing(&["web", "db"]).trim_end_matches(']'));
	let fake = fake_podman::start(move |method, target| {
		if method == "GET" && target.contains("/containers/json") {
			return (200, project.clone());
		}
		route(method, target, Some("wrong-hash"))
	});
	let engine = engine_for(&fake, "proj");
	let err = engine
		.up(&file)
		.await
		.expect_err("a member without a service label must refuse the replacement");
	let text = err.to_string();
	assert!(
		text.contains("proj-stray") && text.contains("no service label"),
		"{text}"
	);
	let requests = fake.requests.lock().unwrap().clone();
	assert!(!pod_deleted(&requests), "the pod was deleted: {requests:?}");
}
