//! A pre_start step left behind by an interrupted `up` is removed by `down` of
//! the service that owns it.
//!
//! The step container is labelled with its own step name, `web-pre-start-1`,
//! and the name is what `down` would look up. The owner is the service the step
//! name starts from, so `down` finds the step through the owner.

use crate::engine::fake_podman;
use crate::engine::Engine;

const FILE: &str = "services:\n  web:\n    image: alpine\n";

/// The step `up` made for `proj-web-1` and never removed.
const LEFTOVER_STEP: &str = r#"[{"Id":"def","Names":["/proj-web-1-pre-start-7-1-1"],"Image":"alpine","ImageID":"sha256:y","State":"exited","Labels":{"podup.project":"proj","podup.service":"web-pre-start-1","podup.config-hash":"h"}}]"#;

/// A step of a service this file does not declare: `down` does not own it.
const UNDECLARED_STEP: &str = r#"[{"Id":"ghi","Names":["/proj-api-pre-start-1-1-1"],"Image":"alpine","ImageID":"sha256:z","State":"exited","Labels":{"podup.project":"proj","podup.service":"api-pre-start-1","podup.config-hash":"h"}}]"#;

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
async fn down_removes_a_leftover_pre_start_step_of_its_owner_service() {
	let fake = host(LEFTOVER_STEP);
	let e = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	e.down(&crate::parse_str(FILE).unwrap())
		.await
		.expect("down removes the leftover step");
	assert!(
		container_deletes(&fake)
			.iter()
			.any(|r| r.contains("/proj-web-1-pre-start-7-1-1")),
		"the leftover pre_start step was not removed: {:?}",
		fake.requests.lock().unwrap()
	);
}

/// Control: a step of a service the file does not declare is not swept by
/// `down`; removing undeclared containers is `--remove-orphans`.
#[tokio::test]
async fn down_leaves_a_step_of_a_service_the_file_does_not_declare() {
	let fake = host(UNDECLARED_STEP);
	let e = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	e.down(&crate::parse_str(FILE).unwrap()).await.unwrap();
	assert!(
		container_deletes(&fake).is_empty(),
		"an undeclared step was removed: {:?}",
		fake.requests.lock().unwrap()
	);
}

/// The file declares a service named like a step of `web`. Its container is
/// that service's own, so `down web` does not remove it.
const LOOKALIKE_FILE: &str =
	"services:\n  web:\n    image: alpine\n  web-pre-start-1:\n    image: alpine\n";

/// A container of the declared service `web-pre-start-1`.
const DECLARED_LOOKALIKE: &str = r#"[{"Id":"jkl","Names":["/proj-web-pre-start-1"],"Image":"alpine","ImageID":"sha256:w","State":"running","Labels":{"podup.project":"proj","podup.service":"web-pre-start-1","podup.config-hash":"h"}}]"#;

#[tokio::test]
async fn down_of_web_leaves_a_declared_service_named_like_a_step() {
	let fake = host(DECLARED_LOOKALIKE);
	let e = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	e.down_selected(
		&crate::parse_str(LOOKALIKE_FILE).unwrap(),
		false,
		&["web".to_string()],
	)
	.await
	.expect("down of web succeeds");
	assert!(
		container_deletes(&fake).is_empty(),
		"down web removed the container of web-pre-start-1: {:?}",
		fake.requests.lock().unwrap()
	);
}

/// `down web` on its own also removes the step an interrupted `up` left for it.
#[tokio::test]
async fn down_of_web_alone_removes_its_leftover_pre_start_step() {
	let fake = host(LEFTOVER_STEP);
	let e = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	e.down_selected(
		&crate::parse_str(FILE).unwrap(),
		false,
		&["web".to_string()],
	)
	.await
	.expect("down of web removes the leftover step");
	assert!(
		container_deletes(&fake)
			.iter()
			.any(|r| r.contains("/proj-web-1-pre-start-7-1-1")),
		"the leftover pre_start step was not removed: {:?}",
		fake.requests.lock().unwrap()
	);
}
