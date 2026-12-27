//! One fixture, three surfaces: `config`, `audit` and the Quadlet export
//! must report the same effective value for the same service.
//!
//! The fixture carries the three shapes the profile meets: a key the file
//! writes, a key the file leaves out, and a key inherited through `extends:`.

use serde_yaml::Value;
use std::process::Command;
use tempfile::tempdir;

const FIXTURE: &str = r#"
services:
  base:
    image: alpine
    x-podup-profile: hardened
    networks: [front]
  web:
    extends: base
    read_only: false
    mem_limit: 256m
  plain:
    image: alpine
networks:
  front:
"#;

#[test]
fn config_audit_and_quadlet_agree_on_the_effective_values() {
	let dir = tempdir().unwrap();
	let compose = dir.path().join("compose.yaml");
	std::fs::write(&compose, FIXTURE).unwrap();
	let path = compose.to_str().unwrap();

	let config = Command::new(env!("CARGO_BIN_EXE_podup"))
		.args(["-f", path, "-p", "tparity", "config"])
		.output()
		.expect("run podup config");
	assert!(config.status.success(), "config failed");
	let config: Value = serde_yaml::from_slice(&config.stdout).expect("config YAML parses");
	let services = config["services"].as_mapping().expect("services mapping");
	let base = &services[Value::from("base")];
	let web = &services[Value::from("web")];
	let plain = &services[Value::from("plain")];
	assert_eq!(base["mem_limit"], "512m");
	assert_eq!(base["memswap_limit"], "512m");
	assert_eq!(base["pids_limit"], 256);
	assert_eq!(base["read_only"], true);
	assert_eq!(web["mem_limit"], "256m");
	assert_eq!(web["memswap_limit"], "256m");
	assert_eq!(web["read_only"], false);
	assert!(base["cap_drop"].as_sequence().is_some());
	assert!(web["cap_drop"].as_sequence().is_some());
	assert!(plain.get("cap_drop").is_none());

	let quadlet = Command::new(env!("CARGO_BIN_EXE_podup"))
		.args(["-f", path, "-p", "tparity", "generate", "quadlet"])
		.output()
		.expect("run podup generate quadlet");
	assert!(quadlet.status.success(), "generate quadlet failed");
	let quadlet = String::from_utf8_lossy(&quadlet.stdout);
	// Each unit is checked on its own, so a value that lands in the wrong
	// container cannot pass by appearing in a sibling's unit.
	let base_unit = unit(&quadlet, "base");
	let web_unit = unit(&quadlet, "web");
	for expected in [
		"ReadOnly=true",
		"RunInit=true",
		"DropCapability=ALL",
		"Tmpfs=/tmp:size=64m,nosuid,nodev",
		"Memory=512m",
		"PodmanArgs=--memory-swap=\"512m\"",
		"PodmanArgs=--cpus=\"1\"",
		"PidsLimit=256",
		"NoNewPrivileges=true",
		"Restart=on-failure",
		"StartLimitBurst=4",
		"StartLimitIntervalSec=infinity",
	] {
		assert!(
			base_unit.contains(expected),
			"base is missing {expected}: {base_unit}"
		);
	}
	// `web` writes `read_only: false`, so the profile fills nothing there,
	// and it writes its own memory limit.
	assert!(!web_unit.contains("ReadOnly=true"), "{web_unit}");
	for expected in [
		"RunInit=true",
		"DropCapability=ALL",
		"Tmpfs=/tmp:size=64m,nosuid,nodev",
		"Memory=256m",
		"PodmanArgs=--memory-swap=\"256m\"",
		"PodmanArgs=--cpus=\"1\"",
		"PidsLimit=256",
		"NoNewPrivileges=true",
		"Restart=on-failure",
		"StartLimitBurst=4",
		"StartLimitIntervalSec=infinity",
	] {
		assert!(
			web_unit.contains(expected),
			"web is missing {expected}: {web_unit}"
		);
	}

	let audit = Command::new(env!("CARGO_BIN_EXE_podup"))
		.args(["-f", path, "-p", "tparity", "audit", "--format", "json"])
		.output()
		.expect("run podup audit");
	let audit: serde_json::Value =
		serde_json::from_slice(&audit.stdout).expect("audit JSON parses");
	let findings = audit["findings"].as_array().expect("findings array");
	let profiled: Vec<_> = findings
		.iter()
		.filter(|finding| matches!(finding["service"].as_str(), Some("base" | "web")))
		.collect();
	for check in [
		"no_cap_drop_all",
		"no_new_privileges_off",
		"no_pids_limit",
		"swap_unbounded",
		"no_cpu_limit",
		"no_init",
		"no_restart_policy",
	] {
		assert!(
			!profiled.iter().any(|finding| finding["check"] == check),
			"{check} fired for a profiled service: {profiled:?}"
		);
	}
	assert!(
		profiled
			.iter()
			.any(|finding| finding["service"] == "web" && finding["check"] == "writable_root"),
		"writable_root must fire for web: {profiled:?}"
	);
	assert!(
		!profiled
			.iter()
			.any(|finding| finding["service"] == "base" && finding["check"] == "writable_root"),
		"writable_root must not fire for base: {profiled:?}"
	);
}

/// The unit of `service` in a `generate quadlet` listing: from its
/// `# <project>-<service>.container` header to the next unit's header.
fn unit<'a>(listing: &'a str, service: &str) -> &'a str {
	listing
		.split("# tparity-")
		.find(|unit| unit.starts_with(&format!("{service}.container")))
		.unwrap_or_else(|| panic!("no unit for {service}: {listing}"))
}
