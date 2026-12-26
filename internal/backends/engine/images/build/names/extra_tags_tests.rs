//! The tag requests `apply_extra_tags` sends for `build.tags` entries.

use crate::engine::fake_podman;
use crate::engine::Engine;

/// The `POST .../tag` requests a build with `build.tags: [extra]` sends for an
/// image it built as `app:1`.
async fn tag_requests(extra: &str) -> Vec<String> {
	let fake = fake_podman::start(|method, _| {
		if method == "POST" {
			(200, String::new())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let engine = Engine::new(fake.client(), "proj".into());
	let file = crate::parse_str(&format!(
		"services:\n  app:\n    image: app:1\n    build:\n      context: .\n      tags: [\"{extra}\"]\n"
	))
	.unwrap();
	let build = file.services["app"].build.as_ref().unwrap();
	engine
		.apply_extra_tags(build, "app:1", "app:1")
		.await
		.unwrap();
	let requests = fake.requests.lock().unwrap().clone();
	requests
		.into_iter()
		.filter(|r| r.contains("/tag"))
		.collect()
}

/// A registry port is part of the repository, so the tag is `latest`.
#[tokio::test]
async fn untagged_extra_tag_with_a_registry_port_keeps_the_port_in_the_repository() {
	let tags = tag_requests("localhost:5000/app").await;
	assert_eq!(tags.len(), 1, "one extra tag is one tag request: {tags:?}");
	assert!(
		tags[0].contains("repo=localhost%3A5000%2Fapp&tag=latest"),
		"the port must stay in the repository: {tags:?}"
	);
}

/// The control: a tag after the port is still the tag.
#[tokio::test]
async fn tagged_extra_tag_with_a_registry_port_keeps_its_tag() {
	let tags = tag_requests("localhost:5000/app:v2").await;
	assert_eq!(tags.len(), 1, "one extra tag is one tag request: {tags:?}");
	assert!(
		tags[0].contains("repo=localhost%3A5000%2Fapp&tag=v2"),
		"the tag after the port is the tag: {tags:?}"
	);
}
