//! `down` never removes a network the compose file declares `external: true`,
//! even when that network carries this project's label.
//!
//! Another file of the same project may create the network and this one only
//! refers to it, so the label alone does not make it this file's to remove.

use crate::engine::fake_podman;
use crate::engine::Engine;

const FILE: &str = "\
services:
  web:
    image: alpine
networks:
  shared:
    external: true
    name: p_default
";

fn host() -> fake_podman::FakePodman {
	fake_podman::start(move |method, target| {
		if method == "GET" && target.contains("/networks/json") {
			(
				200,
				r#"[{"name":"p_default","Labels":{"podup.project":"p"}},{"name":"p_other","Labels":{"podup.project":"p"}}]"#
					.to_string(),
			)
		} else if method == "GET" && target.contains("/containers/json") {
			(200, "[]".to_string())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	})
}

fn network_deletes(fake: &fake_podman::FakePodman) -> Vec<String> {
	fake.requests
		.lock()
		.unwrap()
		.iter()
		.filter(|r| r.starts_with("DELETE ") && r.contains("/networks/"))
		.cloned()
		.collect()
}

#[tokio::test]
async fn down_keeps_an_external_network_that_carries_the_project_label() {
	let fake = host();
	let e = Engine::with_base_dir(fake.client(), "p".into(), std::env::temp_dir());
	e.down(&crate::parse_str(FILE).unwrap())
		.await
		.expect("down succeeds");
	let deletes = network_deletes(&fake);
	assert!(
		!deletes.iter().any(|r| r.contains("/networks/p_default")),
		"an external network was removed: {:?}",
		fake.requests.lock().unwrap()
	);
}

/// Control: a project network the file does not declare is still swept.
#[tokio::test]
async fn down_still_sweeps_an_undeclared_project_network() {
	let fake = host();
	let e = Engine::with_base_dir(fake.client(), "p".into(), std::env::temp_dir());
	e.down(&crate::parse_str(FILE).unwrap())
		.await
		.expect("down succeeds");
	let deletes = network_deletes(&fake);
	assert!(
		deletes.iter().any(|r| r.contains("/networks/p_other")),
		"the undeclared project network was not swept: {:?}",
		fake.requests.lock().unwrap()
	);
}
