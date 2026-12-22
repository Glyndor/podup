//! What `run` puts in the container it creates: each flag reaches the create
//! request. The engine is a fake Unix socket, so nothing here touches Podman.
//! Every run detaches (`-d`), which keeps the session off the attach stream.

#![cfg(unix)]

use std::fs;

#[path = "../../hostile/support/fake_engine.rs"]
mod fake_engine;
#[path = "../../hostile/support/host_files.rs"]
mod host_files;

use fake_engine::FakeEngine;
use host_files::{accepts, body};
use serde_json::{json, Value};

const COMPOSE: &str = "\
services:
  web:
    image: web-image
    command: [\"serve\"]
    ports:
      - \"8080:80\"
    labels:
      declared: \"yes\"
volumes:
  cache: {}
";

fn engine() -> FakeEngine {
	let engine = FakeEngine::start(accepts);
	fs::write(engine.dir().join("compose.yaml"), COMPOSE).unwrap();
	engine
}

/// Run `podup -p proj -f compose.yaml run -d <flags> web <cmd>` and give back
/// the body of the create request the engine received.
fn created(flags: &[&str]) -> Value {
	let engine = engine();
	let mut args = vec!["-p", "proj", "-f", "compose.yaml", "run", "-d"];
	args.extend_from_slice(flags);
	args.extend(["web", "echo", "hi"]);
	let (code, output) = engine.run_with_status(None, &[], &args);
	assert_eq!(code, Some(0), "{output}");
	let requests = engine.requests();
	let request = requests
		.iter()
		.find(|r| {
			let line = String::from_utf8_lossy(r);
			line.starts_with("POST")
				&& line
					.lines()
					.next()
					.is_some_and(|l| l.contains("/containers/create"))
		})
		.unwrap_or_else(|| panic!("nothing was created:\n{}", engine.sent()));
	serde_json::from_slice(&body(request)).expect("the create request is JSON")
}

#[test]
fn the_command_and_the_declared_settings_are_the_baseline() {
	let spec = created(&[]);
	assert_eq!(spec["command"], json!(["echo", "hi"]));
	assert!(spec.get("user").is_none(), "{spec}");
	assert!(spec.get("work_dir").is_none(), "{spec}");
	assert!(spec.get("entrypoint").is_none(), "{spec}");
	assert!(
		spec["portmappings"].as_array().is_none_or(|p| p.is_empty()),
		"a one-off does not publish the service ports by default: {spec}"
	);
}

#[test]
fn user_reaches_the_create_request() {
	assert_eq!(created(&["-u", "1000:1000"])["user"], "1000:1000");
	assert_eq!(created(&["--user", "nobody"])["user"], "nobody");
}

#[test]
fn workdir_reaches_the_create_request() {
	assert_eq!(created(&["-w", "/srv/app"])["work_dir"], "/srv/app");
	assert_eq!(created(&["--workdir", "/tmp"])["work_dir"], "/tmp");
}

#[test]
fn entrypoint_reaches_the_create_request() {
	assert_eq!(
		created(&["--entrypoint", "/bin/sh"])["entrypoint"],
		json!(["/bin/sh"])
	);
}

#[test]
fn env_reaches_the_create_request() {
	let spec = created(&["-e", "A=1", "--env", "B=two"]);
	assert_eq!(spec["env"]["A"], "1", "{spec}");
	assert_eq!(spec["env"]["B"], "two", "{spec}");
}

#[test]
fn labels_reach_the_create_request_next_to_the_declared_ones() {
	let spec = created(&["-l", "team=blue", "--label", "tier=web"]);
	assert_eq!(spec["labels"]["team"], "blue", "{spec}");
	assert_eq!(spec["labels"]["tier"], "web", "{spec}");
	assert_eq!(spec["labels"]["declared"], "yes", "{spec}");
}

#[test]
fn a_bind_volume_is_mounted_where_it_was_asked() {
	let spec = created(&["-v", "/srv/data:/data:ro"]);
	let mounts = spec["mounts"].as_array().expect("mounts");
	let mount = mounts
		.iter()
		.find(|m| m["destination"] == "/data")
		.unwrap_or_else(|| panic!("no mount at /data: {spec}"));
	assert_eq!(mount["type"], "bind", "{mount}");
	assert_eq!(mount["source"], "/srv/data", "{mount}");
	assert!(
		mount["options"]
			.as_array()
			.is_some_and(|o| o.iter().any(|v| v == "ro")),
		"{mount}"
	);
}

#[test]
fn a_named_volume_is_attached_where_it_was_asked() {
	let spec = created(&["--volume", "cache:/cache"]);
	let volumes = spec["volumes"].as_array().expect("volumes");
	assert!(
		volumes
			.iter()
			.any(|v| v["Dest"] == "/cache"
				&& v["Name"].as_str().is_some_and(|n| n.ends_with("cache"))),
		"{spec}"
	);
}

#[test]
fn publish_maps_the_port_it_was_given() {
	let spec = created(&["-p", "9090:90"]);
	let ports = spec["portmappings"].as_array().expect("portmappings");
	assert!(
		ports
			.iter()
			.any(|p| p["host_port"] == 9090 && p["container_port"] == 90),
		"{spec}"
	);
	assert!(
		ports.iter().all(|p| p["container_port"] != 80),
		"-p does not bring the declared ports along: {spec}"
	);
}

#[test]
fn service_ports_publishes_the_declared_ports() {
	for flag in ["-P", "--service-ports"] {
		let spec = created(&[flag]);
		let ports = spec["portmappings"].as_array().expect("portmappings");
		assert!(
			ports
				.iter()
				.any(|p| p["host_port"] == 8080 && p["container_port"] == 80),
			"{flag}: {spec}"
		);
	}
}

#[test]
fn interactive_keeps_stdin_open() {
	assert_eq!(created(&["-i"])["stdin"], true);
	let spec = created(&[]);
	assert!(spec["stdin"].is_null() || spec["stdin"] == false, "{spec}");
}

#[test]
fn name_sets_the_container_name() {
	assert_eq!(created(&["--name", "one-off"])["name"], "one-off");
}
