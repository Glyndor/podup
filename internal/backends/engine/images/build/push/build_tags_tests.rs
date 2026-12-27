//! `push` sends each `build.tags` entry of a service, including a build-only
//! service whose own name is local.

use super::PushOptions;
use crate::engine::fake_podman;

fn opts() -> PushOptions {
	PushOptions::new(false, None)
}

#[tokio::test]
async fn push_sends_the_build_tags_of_a_service_without_image() {
	let fake = fake_podman::start(|_, _| (200, "{}".to_string()));
	let e = crate::engine::Engine::new(fake.client(), "proj".into());
	let file = crate::parse_str(
		"services:\n  app:\n    build:\n      context: .\n      tags: [myorg/app:1.0, myorg/app:latest]\n",
	)
	.unwrap();

	e.push_with_quiet(&file, &[], opts(), false)
		.await
		.expect("both tags push");

	let seen = fake.requests.lock().unwrap().clone();
	let pushes: Vec<&String> = seen.iter().filter(|r| r.contains("/push")).collect();
	assert_eq!(pushes.len(), 2, "one push per build tag: {seen:?}");
	assert!(pushes
		.iter()
		.any(|r| r.contains("destination=myorg%2Fapp%3A1.0")));
	assert!(pushes
		.iter()
		.any(|r| r.contains("destination=myorg%2Fapp%3Alatest")));
	assert!(
		!seen.iter().any(|r| r.contains("proj-app")),
		"the local project-scoped name is not pushed: {seen:?}"
	);
}

/// A build-only service whose `build.tags` are not built yet stops the push with
/// an error that names the build step, and nothing is sent to the registry.
#[tokio::test]
async fn push_refuses_build_tags_that_are_not_built_yet() {
	let fake = fake_podman::start(|method, _| {
		if method == "GET" {
			(404, r#"{"message":"not found"}"#.to_string())
		} else {
			(200, "{}".to_string())
		}
	});
	let e = crate::engine::Engine::new(fake.client(), "proj".into());
	let file = crate::parse_str(
		"services:\n  app:\n    build:\n      context: .\n      tags: [myorg/app:1.0]\n",
	)
	.unwrap();

	let err = e
		.push_with_quiet(&file, &[], opts(), false)
		.await
		.unwrap_err();
	assert!(
		err.to_string().contains("podup build app"),
		"the error names the build step: {err}"
	);
	let seen = fake.requests.lock().unwrap().clone();
	assert!(
		!seen.iter().any(|r| r.contains("/push")),
		"nothing is pushed before the build: {seen:?}"
	);
}

/// The control: a tag equal to the service's `image:` is pushed once.
#[tokio::test]
async fn push_does_not_repeat_an_image_listed_again_as_a_build_tag() {
	let fake = fake_podman::start(|_, _| (200, "{}".to_string()));
	let e = crate::engine::Engine::new(fake.client(), "proj".into());
	let file = crate::parse_str(
		"services:\n  app:\n    image: registry.example/app:1\n    build:\n      context: .\n      tags: [registry.example/app:1]\n",
	)
	.unwrap();

	e.push_with_quiet(&file, &[], opts(), false)
		.await
		.expect("the image pushes");

	let seen = fake.requests.lock().unwrap().clone();
	assert_eq!(
		seen.iter().filter(|r| r.contains("/push")).count(),
		1,
		"the image is pushed once: {seen:?}"
	);
}
