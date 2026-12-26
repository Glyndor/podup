//! `run` of a service with `build:` and `pull_policy: build` builds it again,
//! as `up` does, even when its image is already on the host.

use crate::engine::fake_podman::{self, FakeReply};
use crate::engine::{Engine, RunOptions};

/// A host that already has every image and accepts a build.
fn warm_host(chunks: Vec<String>) -> fake_podman::FakePodman {
	fake_podman::start_replying(move |method, target| {
		if method == "POST" && target.contains("/build?") {
			FakeReply::ChunkedEnd(chunks.clone())
		} else if method == "GET" && target.contains("/images/") {
			FakeReply::Body(200, r#"{"Id":"sha256:cafe"}"#.to_string())
		} else if method == "POST" {
			FakeReply::Body(200, r#"{"Id":"cafe"}"#.to_string())
		} else {
			FakeReply::Body(404, r#"{"message":"not found"}"#.to_string())
		}
	})
}

/// The number of builds a detached `run` of `app` issues.
async fn builds_issued_by_run(
	pull_policy: &str,
	no_build: bool,
	pull_override: Option<&str>,
) -> usize {
	let ctx = tempfile::tempdir().expect("tempdir");
	std::fs::write(ctx.path().join("Dockerfile"), b"FROM scratch\n").expect("write Dockerfile");
	let fake = warm_host(vec![
		"{\"stream\":\"Successfully tagged localhost/pp-run:1\\n\"}\n".to_string(),
	]);
	let mut engine = Engine::with_base_dir(fake.client(), "proj".into(), ctx.path().to_path_buf());
	engine.no_warn = true;
	engine.no_build = no_build;
	engine.pull_policy_override = pull_override.map(str::to_string);
	let file = crate::parse_str(&format!(
		"services:\n  app:\n    image: localhost/pp-run:1\n    build:\n      context: .\n    pull_policy: {pull_policy}\n"
	))
	.unwrap();
	let options = RunOptions {
		cmd: vec![],
		rm: false,
		// Detached, so the run returns as soon as the container is started.
		detach: true,
		env_overrides: vec![],
		name_override: None,
		service_ports: false,
	};
	engine
		.run(&file, "app", options)
		.await
		.expect("a detached run succeeds");
	let seen = fake.requests.lock().unwrap();
	seen.iter().filter(|r| r.contains("/build?")).count()
}

#[tokio::test]
async fn run_rebuilds_a_present_image_under_pull_policy_build() {
	assert_eq!(builds_issued_by_run("build", false, None).await, 1);
}

/// The controls: the default policy keeps a present image, `--no-build` still
/// suppresses the build, and a `--pull` override replaces the policy.
#[tokio::test]
async fn run_keeps_a_present_image_without_pull_policy_build() {
	assert_eq!(builds_issued_by_run("missing", false, None).await, 0);
	assert_eq!(builds_issued_by_run("build", true, None).await, 0);
	assert_eq!(
		builds_issued_by_run("build", false, Some("missing")).await,
		0
	);
}
