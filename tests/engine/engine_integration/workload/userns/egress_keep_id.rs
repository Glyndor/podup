//! A `keep-id` container that holds the whole ID range must not stop an
//! `x-podup-egress` project from starting its proxy.
//!
//! The proxy asks for a 1024-ID block. When rootless Podman has no unused IDs
//! left, podup creates the proxy with an explicit block instead, so the
//! `up` still succeeds. The holder is a `keep-id` container with no size, which
//! takes the whole range. Removing it at the end runs on every path, through a
//! guard, so a failed assertion leaves nothing behind.

use std::process::Command;

use super::{podman, podman_socket_url, proj, run};

/// Removes the holder container and the project when the test ends, also on a
/// panic.
struct Cleanup {
	socket: String,
	holder: String,
	compose: String,
	project: String,
}

impl Drop for Cleanup {
	fn drop(&mut self) {
		let _ = Command::new("podman")
			.args(["--url", &self.socket, "rm", "-f", &self.holder])
			.output();
		let _ = run(&["-f", &self.compose, "-p", &self.project, "down"]);
	}
}

fn state(socket: &str, name: &str) -> String {
	Command::new("podman")
		.args([
			"--url",
			socket,
			"inspect",
			"--format",
			"{{.State.Status}}",
			name,
		])
		.output()
		.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
		.unwrap_or_default()
}

#[tokio::test]
async fn egress_proxy_starts_beside_a_keep_id_holder() {
	let Some(socket) = podman_socket_url() else {
		return;
	};
	if podman().await.is_none() {
		return;
	}
	let dir = tempfile::tempdir().unwrap();
	let project = proj("egressidk");
	let holder = format!("{project}-holder");
	let compose = dir.path().join("docker-compose.yml");
	std::fs::write(
		&compose,
		"services:\n  web:\n    image: alpine:latest\n    command: [\"sleep\", \"infinity\"]\n    \
		 networks: [inner]\n    x-podup-egress:\n      - host: example.com\n    \
		 stop_grace_period: 0s\nnetworks:\n  inner:\n    internal: true\n",
	)
	.unwrap();
	let c = compose.to_str().unwrap().to_string();

	// Created, never started: this is the state users reach with a stopped
	// keep-id container that still holds the whole range.
	let held = Command::new("podman")
		.args([
			"--url",
			&socket,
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
		.unwrap();
	let _guard = Cleanup {
		socket: socket.clone(),
		holder: holder.clone(),
		compose: c.clone(),
		project: project.clone(),
	};
	assert!(
		held.status.success(),
		"holder create failed: {}",
		String::from_utf8_lossy(&held.stderr)
	);

	let up = run(&["-f", &c, "-p", &project, "up", "-d"]);
	let proxy = format!("{project}-web-egress-1");
	let holder_state = state(&socket, &holder);
	let proxy_state = state(&socket, &proxy);
	let proxy_mappings = Command::new("podman")
		.args([
			"--url",
			&socket,
			"inspect",
			"--format",
			"{{json .HostConfig.IDMappings}}",
			&proxy,
		])
		.output()
		.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
		.unwrap_or_default();

	assert!(
		up.status.success(),
		"up failed: {}",
		String::from_utf8_lossy(&up.stderr)
	);
	assert_eq!(
		holder_state, "created",
		"keep-id holder is not in created state"
	);
	assert_eq!(proxy_state, "running", "proxy {proxy} is not running");
	// The explicit block must reach Podman: one UID range of 1024 IDs.
	let v: serde_json::Value = serde_json::from_str(&proxy_mappings).unwrap_or_default();
	let uid_map = v["UidMap"].as_array().cloned().unwrap_or_default();
	assert_eq!(uid_map.len(), 1, "proxy UidMap: {proxy_mappings}");
	assert!(
		uid_map[0].as_str().is_some_and(|s| s.ends_with(":1024")),
		"proxy UidMap is not a 1024-ID block: {proxy_mappings}"
	);
}
