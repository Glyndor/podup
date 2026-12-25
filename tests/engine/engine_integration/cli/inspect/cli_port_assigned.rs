//! CLI binary integration test: a container port with no host port gets the
//! host port from the engine, and `audit` must report it as engine-assigned.
use super::*;
use std::fs;
use std::process::Command;
use tempfile::tempdir;

#[tokio::test]
async fn an_engine_assigned_port_is_what_audit_reported() {
	if super::podman().await.is_none() {
		return;
	}
	let dir = tempdir().unwrap();
	let compose = dir.path().join("docker-compose.yml");
	let proj = format!("t{}-clpas", std::process::id());
	// Container port only, no host port: the engine picks the host port.
	fs::write(
		&compose,
		"services:\n  web:\n    image: alpine:latest\n    command: [\"sleep\", \"infinity\"]\n    ports:\n      - \"8080\"\n",
	)
	.unwrap();
	let file = compose.to_str().unwrap();

	let up = Command::new(bin())
		.args(["-f", file, "-p", &proj, "up", "--detach"])
		.output()
		.unwrap();
	let port = Command::new(bin())
		.args(["-f", file, "-p", &proj, "port", "web", "8080"])
		.output()
		.unwrap();
	let audit = Command::new(bin())
		.args(["-f", file, "audit", "--format", "json"])
		.output()
		.unwrap();
	// Tear down before any assertion can fail, so the project never outlives
	// the test.
	Command::new(bin())
		.args(["-f", file, "-p", &proj, "down"])
		.output()
		.unwrap();

	assert!(
		up.status.success(),
		"up failed: {}",
		String::from_utf8_lossy(&up.stderr)
	);
	assert!(
		port.status.success(),
		"port failed: {}",
		String::from_utf8_lossy(&port.stderr)
	);
	let port_out = String::from_utf8_lossy(&port.stdout).to_string();
	let first_line = port_out
		.lines()
		.find(|l| !l.trim().is_empty())
		.unwrap_or_default()
		.trim()
		.to_string();
	let assigned: u16 = first_line
		.rsplit(':')
		.next()
		.unwrap_or_default()
		.parse()
		.unwrap_or_else(|_| panic!("port did not print a host port number: {port_out:?}"));
	assert!(
		assigned > 0,
		"engine-assigned host port must be > 0, got {assigned} from {first_line:?}"
	);

	let audit_out = String::from_utf8_lossy(&audit.stdout).to_string();
	let report: serde_json::Value = serde_json::from_str(audit_out.trim())
		.unwrap_or_else(|e| panic!("audit --format json did not parse ({e}): {audit_out:?}"));
	let findings = report["findings"].as_array().cloned().unwrap_or_default();
	let for_web: Vec<&serde_json::Value> = findings
		.iter()
		.filter(|f| f["service"] == "web" && f["check"] == "port_published_on_all_interfaces")
		.collect();
	assert!(
		for_web
			.iter()
			.any(|f| f["reason"].as_str().unwrap_or_default().contains("engine-assigned")),
		"audit must report web's port as an engine-assigned host port; engine assigned {assigned} from {first_line:?}; findings: {findings:#?}"
	);
	assert!(
		for_web
			.iter()
			.all(|f| f["reason"].as_str().unwrap_or_default().contains("engine-assigned")),
		"audit must not report a fixed host port for web (engine assigned {assigned}): {for_web:#?}"
	);
}
