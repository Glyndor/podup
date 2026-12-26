//! The `--env-file` list of a one-off `run` interpolates the compose file and the
//! `env_file:` entries. Its variables are not added to the container: the
//! container takes the service's own `environment:` and the `-e` overrides, and
//! a bare key of `environment:` reads the list.

use crate::engine::fake_podman::{self, FakePodman};
use crate::engine::Engine;

/// The service keeps one value of its own and reads one name from the list.
const FILE: &str = "\
services:
  app:
    image: img
    environment:
      - KEPT=service
      - FROM_LIST
";

fn engine(base_dir: &std::path::Path, env_files: &[&str]) -> (FakePodman, Engine) {
	let fake = fake_podman::start(|method, target| {
		if method == "GET" && target.contains("/images/") {
			(200, "{}".to_string())
		} else if method == "POST" {
			(200, r#"{"Id":"cafe"}"#.to_string())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), base_dir.to_path_buf())
		.with_run_env_files(env_files.iter().map(|f| (*f).to_string()).collect());
	(fake, engine)
}

/// The body of the `POST /containers/create` the fake was asked to send.
fn container_create_body(fake: &FakePodman) -> serde_json::Value {
	let requests = fake.requests.lock().unwrap();
	let bodies = fake.bodies.lock().unwrap();
	let index = requests
		.iter()
		.position(|r| r.contains("/containers/create"))
		.expect("the run creates its container");
	serde_json::from_slice(&bodies[index]).expect("the create payload is JSON")
}

/// A variable of the `--env-file` that the service does not name stays out of the
/// one-off container. A name the service lists bare still takes its value from
/// the list, and the `-e` override still reaches the container.
#[tokio::test]
async fn a_run_does_not_put_the_env_file_values_in_its_container() {
	let dir = tempfile::tempdir().unwrap();
	std::fs::write(
		dir.path().join("prod.env"),
		"SECRET_TOKEN=s3cret\nFROM_LIST=from-list\n",
	)
	.unwrap();
	let (fake, engine) = engine(dir.path(), &["prod.env"]);
	let file = crate::parse_str(FILE).expect("the fixture parses");
	let options = crate::engine::RunOptions {
		detach: true,
		env_overrides: vec!["FROM_RUN=yes".into()],
		..Default::default()
	};

	engine
		.run(&file, "app", options)
		.await
		.expect("a detached run against the fake succeeds");

	let body = container_create_body(&fake);
	assert!(
		body["env"].get("SECRET_TOKEN").is_none(),
		"a value only the --env-file sets must not reach the one-off container: {body}"
	);
	assert_eq!(body["env"]["KEPT"], "service", "{body}");
	assert_eq!(body["env"]["FROM_LIST"], "from-list", "{body}");
	assert_eq!(body["env"]["FROM_RUN"], "yes", "{body}");
}
