//! A `run` that a stale pod refuses creates none of the service's dependencies.

use crate::engine::fake_podman;
use crate::engine::Engine;

const FILE: &str = "x-podman-pod: true\nservices:\n  app:\n    image: img\n    depends_on: [db]\n  db:\n    image: postgres\n";

#[tokio::test]
async fn a_stale_pod_refuses_run_before_a_dependency_is_created() {
	let fake = fake_podman::start(|method, target| {
		if method == "GET" && target.contains("/pods/") && target.contains("/json") {
			(
				200,
				r#"{"Name":"proj","Labels":{"podup.project":"proj","podup.pod-config-hash":"other"},"NumContainers":0}"#
					.to_string(),
			)
		} else if method == "GET" && target.contains("/containers/json") {
			(200, "[]".to_string())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let file = crate::parse_str(FILE).unwrap();
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let options = crate::engine::RunOptions {
		cmd: vec![],
		rm: false,
		detach: true,
		env_overrides: vec![],
		name_override: Some("proj-app-run-1".to_string()),
		service_ports: false,
	};
	let err = engine
		.run(&file, "app", options)
		.await
		.expect_err("run must refuse a stale pod");
	assert!(
		err.to_string()
			.contains("was made from another configuration"),
		"{err}"
	);
	let requests = fake.requests.lock().unwrap().clone();
	assert!(
		!requests
			.iter()
			.any(|r| r.starts_with("POST") && r.contains("/containers/create")),
		"a dependency was created before the refusal: {requests:?}"
	);
}
