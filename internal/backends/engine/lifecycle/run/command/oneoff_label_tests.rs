//! A detached one-off `run` of a service marks its container as a one-off, the
//! same as a job does, so `--remove-orphans` leaves it alone.

use crate::engine::fake_podman;
use crate::engine::Engine;

const FILE: &str = "\
services:
  web:
    image: web-image
";

fn options() -> crate::engine::RunOptions {
	crate::engine::RunOptions {
		cmd: vec![],
		rm: false,
		// Detached, so the run returns as soon as the container is started.
		detach: true,
		env_overrides: vec![],
		name_override: None,
		service_ports: false,
	}
}

#[tokio::test]
async fn a_detached_one_off_of_a_service_is_labelled_as_one() {
	let fake = fake_podman::start(|method, target| {
		if method == "GET" && target.contains("/images/") {
			(200, "{}".to_string())
		} else if method == "POST" {
			(200, r#"{"Id":"cafe"}"#.to_string())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let file = crate::parse_str(FILE).unwrap();

	engine
		.run(&file, "web", options())
		.await
		.expect("a detached run of a service succeeds");

	let bodies = fake.bodies.lock().unwrap();
	let created: serde_json::Value = bodies
		.iter()
		.filter_map(|b| serde_json::from_slice::<serde_json::Value>(b).ok())
		.find(|v: &serde_json::Value| v.to_string().contains("web-image"))
		.expect("a container was created from the service's image");
	assert_eq!(created["labels"]["podup.oneoff"], "true", "{created}");
}
