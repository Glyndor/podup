//! A container that only inherited podup's labels from its image is not a
//! container of the project, so `down` leaves it alone.
//!
//! Podman copies an image's labels onto every container started from that
//! image. An image podup built carries `podup.project` and `podup.service`, so
//! a container started by hand from it looks like a replica of the service.
//! Only podup writes `podup.config-hash`, and only on the containers it creates.

use crate::engine::fake_podman;
use crate::engine::Engine;

const FILE: &str = "services:\n  web:\n    image: alpine\n";

/// One container started by hand from an image podup built: it has the two
/// labels the image carries and not `podup.config-hash`.
const INHERITED: &str = r#"[{"Id":"abc","Names":["/keepme"],"Image":"app-web:latest","ImageID":"sha256:x","State":"running","Labels":{"podup.project":"proj","podup.service":"web"}}]"#;

fn host(listing: &'static str) -> fake_podman::FakePodman {
	fake_podman::start(move |method, target| {
		if method == "GET" && target.contains("/containers/json") {
			(200, listing.to_string())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	})
}

fn container_deletes(fake: &fake_podman::FakePodman) -> Vec<String> {
	fake.requests
		.lock()
		.unwrap()
		.iter()
		.filter(|r| r.starts_with("DELETE ") && r.contains("/containers/"))
		.cloned()
		.collect()
}

#[tokio::test]
async fn down_leaves_a_container_that_only_inherited_the_project_labels() {
	let fake = host(INHERITED);
	let e = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	e.down(&crate::parse_str(FILE).unwrap())
		.await
		.expect("down succeeds with nothing of the project to remove");
	assert!(
		container_deletes(&fake).is_empty(),
		"a container without podup.config-hash was removed: {:?}",
		fake.requests.lock().unwrap()
	);
}

#[tokio::test]
async fn down_by_label_leaves_a_container_that_only_inherited_the_project_labels() {
	let fake = host(INHERITED);
	let e = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	e.down_by_label(false)
		.await
		.expect("the label-only teardown succeeds with nothing to remove");
	assert!(
		container_deletes(&fake).is_empty(),
		"a container without podup.config-hash was removed: {:?}",
		fake.requests.lock().unwrap()
	);
}

/// Control: a container that carries podup's own container labels is still a
/// replica of the service and `down` removes it.
#[tokio::test]
async fn down_removes_a_container_that_carries_the_config_hash() {
	let owned = r#"[{"Id":"abc","Names":["/proj-web-1"],"State":"running","Labels":{"podup.project":"proj","podup.service":"web","podup.config-hash":"h"}}]"#;
	let fake = host(owned);
	let e = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	e.down(&crate::parse_str(FILE).unwrap()).await.unwrap();
	let deletes = container_deletes(&fake);
	assert!(
		deletes.iter().any(|r| r.contains("/proj-web-1")),
		"the owned replica was not removed: {:?}",
		fake.requests.lock().unwrap()
	);
}
