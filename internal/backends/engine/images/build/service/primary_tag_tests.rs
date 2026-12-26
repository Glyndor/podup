//! A build with `build.tags` and no `image:` names the image
//! `<project>-<service>:latest`, and every `build.tags` entry is then attached
//! to that image as an extra tag.

use crate::engine::fake_podman::{self, FakeReply};
use crate::engine::{BuildOptions, Engine};

#[tokio::test]
async fn build_tags_without_image_leave_the_build_under_its_project_scoped_name() {
	let dir = tempfile::tempdir().expect("tempdir");
	std::fs::write(
		dir.path().join("Dockerfile"),
		b"FROM docker.io/library/alpine:3.20\nCMD [\"echo\",\"hi\"]\n",
	)
	.expect("write Dockerfile");
	let fake = fake_podman::start_replying(|method, target| {
		if method == "POST" && target.contains("/build?") {
			FakeReply::ChunkedEnd(vec![
				"{\"stream\":\"Successfully tagged proj-app:latest\\n\"}\n".to_string(),
			])
		} else if method == "POST" && target.contains("/tag") {
			FakeReply::Body(200, String::new())
		} else {
			FakeReply::Body(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), dir.path().to_path_buf());
	let file = crate::parse_str(
		"services:\n  app:\n    build:\n      context: .\n      tags: [myorg/app:latest]\n",
	)
	.expect("the fixture parses");

	engine
		.build_all_with_options(&file, &[], &BuildOptions::default())
		.await
		.expect("a build the fake accepts succeeds");

	let requests = fake.requests.lock().unwrap().clone();
	let build = requests
		.iter()
		.find(|r| r.starts_with("POST ") && r.contains("/build?"))
		.expect("a /build request was issued");
	assert!(
		build.contains("t=docker.io%2Flibrary%2Fproj-app%3Alatest"),
		"the build must be named after the project and service: {build}"
	);
	assert!(
		requests
			.iter()
			.any(|r| r.contains("/tag") && r.contains("repo=docker.io%2Fmyorg%2Fapp&tag=latest")),
		"the build tag must be attached to the built image as an extra tag: {requests:?}"
	);
}
