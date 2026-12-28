//! The generated ingress filter on a real engine: it answers the published
//! address, it refuses what the policy refuses before the service sees the
//! request, and a change of the policy replaces the filter.
//!
//! The tests need the published podup-ingress image and a Podman they can reach.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::process::Command;

use crate::harness::{free_port, podman, run, run_ok, DownGuard, USERNS};

/// The policy the operator wrote: the service answers to one host.
const POLICY: &str = "podup-ingress 1\npublic-host www.example.com\n";

/// The same policy with one more line, to change what the filter does.
const POLICY_CHANGED: &str = "podup-ingress 1\npublic-host www.example.com\nlimit headers 64\n";

/// The project: a service behind the filter, and the filter's published
/// address on the loopback.
fn compose(publish: u16) -> String {
	format!(
		"services:\n  app:\n    image: docker.io/library/nginx:alpine\n    networks: [inside]\n    \
		 x-podup-ingress:\n      policy: ./ingress.policy\n      port: 80\n      publish: \
		 \"127.0.0.1:{publish}\"\nnetworks:\n  inside:\n    internal: true\n"
	)
}

/// The published port of the compose file the guard wrote.
fn published_port(compose_text: &str) -> u16 {
	compose_text
		.lines()
		.find_map(|line| line.trim().strip_prefix("publish: \"127.0.0.1:"))
		.and_then(|rest| rest.strip_suffix('"'))
		.and_then(|rest| rest.parse::<u16>().ok())
		.expect("the published port")
}

/// Removes the holder container when the test ends, also on a panic.
struct Holder(String);

impl Drop for Holder {
	fn drop(&mut self) {
		let _ = Command::new("podman").args(["rm", "-f", &self.0]).output();
	}
}

/// A `GET` of the path, read whole.
fn get(port: u16, path: &str) -> String {
	let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("the published port");
	stream
		.write_all(
			format!("GET {path} HTTP/1.1\r\nHost: www.example.com\r\nConnection: close\r\n\r\n")
				.as_bytes(),
		)
		.expect("the request is written");
	let mut answer = String::new();
	stream
		.read_to_string(&mut answer)
		.expect("the answer is read");
	answer
}

/// The first line of an answer.
fn status(answer: &str) -> String {
	answer.lines().next().unwrap_or_default().to_string()
}

#[tokio::test]
async fn the_filter_answers_the_published_address_and_refuses_what_the_policy_refuses() {
	if podman().await.is_none() {
		return;
	}
	let _userns = USERNS.lock().await;
	let guard = DownGuard::new("ingress", &compose(free_port()));
	// The published address is read from the compose file the guard wrote, so
	// the test and the project agree on one port.
	let compose_path = guard.compose_path().to_string();
	let compose_text = std::fs::read_to_string(&compose_path).expect("the compose file");
	let publish = published_port(&compose_text);

	std::fs::write(
		std::path::Path::new(&compose_path)
			.parent()
			.unwrap()
			.join("ingress.policy"),
		POLICY,
	)
	.expect("the policy is written");

	let out = run_ok(&["-f", &compose_path, "-p", guard.name(), "up", "--wait"]);
	assert!(
		out.status.success(),
		"{}",
		String::from_utf8_lossy(&out.stderr)
	);

	let answer = get(publish, "/");
	assert!(status(&answer).contains("200"), "{answer}");

	let refused = get(publish, "/.env");
	assert!(status(&refused).contains("403"), "{refused}");

	// The service never saw the refused request.
	let logs = run(&["-f", &compose_path, "-p", guard.name(), "logs", "app"]);
	let logs = String::from_utf8_lossy(&logs.stdout).to_string();
	assert!(!logs.contains("/.env"), "{logs}");
}

#[tokio::test]
async fn a_changed_policy_replaces_the_filter_and_a_wrong_digest_creates_nothing() {
	if podman().await.is_none() {
		return;
	}
	let _userns = USERNS.lock().await;
	let guard = DownGuard::new("ingress2", &compose(free_port()));
	let compose_path = guard.compose_path().to_string();
	let directory = std::path::Path::new(&compose_path)
		.parent()
		.unwrap()
		.to_path_buf();
	std::fs::write(directory.join("ingress.policy"), POLICY).expect("the policy is written");

	let out = run_ok(&["-f", &compose_path, "-p", guard.name(), "up", "--wait"]);
	assert!(
		out.status.success(),
		"{}",
		String::from_utf8_lossy(&out.stderr)
	);

	// A policy that changed replaces the filter.
	std::fs::write(directory.join("ingress.policy"), POLICY_CHANGED)
		.expect("the policy is written");
	let out = run_ok(&["-f", &compose_path, "-p", guard.name(), "up", "--wait"]);
	assert!(
		out.status.success(),
		"{}",
		String::from_utf8_lossy(&out.stderr)
	);

	// A pack whose digest does not match creates nothing. The bad variant lives
	// in its own file so the guard's `down -v` still reads the valid compose.
	let text = std::fs::read_to_string(&compose_path).expect("the compose file");
	let wrong = text.replace(
		"      publish:",
		"      pack:\n        name: baseline\n        version: \"1.0.0\"\n        digest: \
		 \"sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\"\n      publish:",
	);
	let wrong_path = directory.join("docker-compose.wrong.yml");
	std::fs::write(&wrong_path, wrong).expect("the compose file");
	let wrong_path = wrong_path.to_str().expect("compose path utf8").to_string();
	let out = run(&["-f", &wrong_path, "-p", guard.name(), "up"]);
	assert!(!out.status.success(), "the wrong digest is refused");
	let stderr = String::from_utf8_lossy(&out.stderr).to_string();
	assert!(stderr.contains("has digest"), "{stderr}");
}

#[tokio::test]
async fn the_filter_starts_beside_a_keep_id_holder() {
	if podman().await.is_none() {
		return;
	}
	let _userns = USERNS.lock().await;
	let guard = DownGuard::new("ingressidk", &compose(free_port()));
	let compose_path = guard.compose_path().to_string();
	let compose_text = std::fs::read_to_string(&compose_path).expect("the compose file");
	let publish = published_port(&compose_text);
	std::fs::write(
		std::path::Path::new(&compose_path)
			.parent()
			.unwrap()
			.join("ingress.policy"),
		POLICY,
	)
	.expect("the policy is written");

	// Created, never started: a stopped keep-id container that holds the whole
	// ID range, which the filter must start beside.
	let holder = format!("{}-holder", guard.name());
	let created = Command::new("podman")
		.args([
			"create",
			"--name",
			&holder,
			"--userns",
			"keep-id",
			"--user",
			"1000:1000",
			"alpine:latest",
			"sleep",
			"infinity",
		])
		.output()
		.expect("podman create runs");
	let _holder = Holder(holder);
	assert!(
		created.status.success(),
		"holder create failed: {}",
		String::from_utf8_lossy(&created.stderr)
	);

	let out = run_ok(&["-f", &compose_path, "-p", guard.name(), "up", "--wait"]);
	assert!(
		out.status.success(),
		"{}",
		String::from_utf8_lossy(&out.stderr)
	);

	let answer = get(publish, "/");
	assert!(status(&answer).contains("200"), "{answer}");
}

/// The containers of the project, by the ownership label podup sets on them.
fn project_containers(project: &str) -> Vec<String> {
	let out = Command::new("podman")
		.args([
			"ps",
			"-a",
			"--filter",
			&format!("label=podup.project={project}"),
			"--format",
			"{{.Names}}",
		])
		.output()
		.expect("podman ps runs");
	String::from_utf8_lossy(&out.stdout)
		.lines()
		.map(str::to_string)
		.collect()
}

/// The host port mappings of one container, as `podman port` prints them.
fn port_mappings(container: &str) -> String {
	let out = Command::new("podman")
		.args(["port", container])
		.output()
		.expect("podman port runs");
	String::from_utf8_lossy(&out.stdout).to_string()
}

#[tokio::test]
async fn only_the_filter_publishes_and_stopping_it_closes_the_address() {
	if podman().await.is_none() {
		return;
	}
	let _userns = USERNS.lock().await;
	let guard = DownGuard::new("ingressrch", &compose(free_port()));
	let compose_path = guard.compose_path().to_string();
	let compose_text = std::fs::read_to_string(&compose_path).expect("the compose file");
	let publish = published_port(&compose_text);
	std::fs::write(
		std::path::Path::new(&compose_path)
			.parent()
			.unwrap()
			.join("ingress.policy"),
		POLICY,
	)
	.expect("the policy is written");

	let out = run_ok(&["-f", &compose_path, "-p", guard.name(), "up", "--wait"]);
	assert!(
		out.status.success(),
		"{}",
		String::from_utf8_lossy(&out.stderr)
	);

	// The service publishes nothing; the filter publishes only the address
	// the operator wrote.
	let names = project_containers(guard.name());
	let filter = names
		.iter()
		.find(|n| n.contains("-app-ingress"))
		.expect("the filter container")
		.clone();
	let app = names
		.iter()
		.find(|n| n.ends_with("-app-1"))
		.expect("the service container");
	assert!(
		port_mappings(app).trim().is_empty(),
		"{}",
		port_mappings(app)
	);
	let filter_ports = port_mappings(&filter);
	assert!(
		filter_ports.contains(&format!("127.0.0.1:{publish}")),
		"{filter_ports}"
	);
	assert_eq!(filter_ports.lines().count(), 1, "{filter_ports}");

	// Another host port reaches nothing; the published address answers.
	let other = free_port();
	assert!(
		TcpStream::connect(("127.0.0.1", other)).is_err(),
		"port {other} is not published"
	);
	let answer = get(publish, "/");
	assert!(status(&answer).contains("200"), "{answer}");

	// With the filter stopped, the published address does not answer.
	let stopped = Command::new("podman")
		.args(["stop", "-t", "1", &filter])
		.output()
		.expect("podman stop runs");
	assert!(stopped.status.success(), "podman stop failed");
	assert!(
		TcpStream::connect(("127.0.0.1", publish)).is_err(),
		"the published address still answers with the filter stopped"
	);
}
