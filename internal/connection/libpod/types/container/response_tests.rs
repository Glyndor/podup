use super::*;
use crate::libpod::types::container::spec::Namespace;

// ---------------------------------------------------------------------------
// Namespace (spec type, tested here to avoid pushing spec.rs over 500 lines)
// ---------------------------------------------------------------------------

#[test]
fn namespace_new_has_no_value() {
	let ns = Namespace::new("host");
	assert_eq!(ns.nsmode, "host");
	assert!(ns.value.is_none());
}

#[test]
fn namespace_container_sets_value() {
	let ns = Namespace::container("other");
	assert_eq!(ns.nsmode, "container");
	assert_eq!(ns.value.as_deref(), Some("other"));
}

#[test]
fn namespace_parse_container_prefix() {
	let ns = Namespace::parse("container:sidecar");
	assert_eq!(ns.nsmode, "container");
	assert_eq!(ns.value.as_deref(), Some("sidecar"));
}

#[test]
fn namespace_parse_plain_mode() {
	let ns = Namespace::parse("host");
	assert_eq!(ns.nsmode, "host");
	assert!(ns.value.is_none());
}

// ---------------------------------------------------------------------------
// Response deserialization
// ---------------------------------------------------------------------------

#[test]
fn container_inspect_deserialize_healthy() {
	let json = r#"{
		"State": {
			"Status": "running",
			"ExitCode": 0,
			"Health": { "Status": "healthy" }
		}
	}"#;
	let ci: ContainerInspect = serde_json::from_str(json).unwrap();
	let state = ci.state.unwrap();
	assert_eq!(state.status.as_deref(), Some("running"));
	assert_eq!(state.exit_code, Some(0));
	assert_eq!(state.health.unwrap().status.as_deref(), Some("healthy"));
}

#[test]
fn container_state_oom_killed_true_and_false() {
	let true_state: ContainerState = serde_json::from_str(r#"{"OOMKilled":true}"#).unwrap();
	let false_state: ContainerState = serde_json::from_str(r#"{"OOMKilled":false}"#).unwrap();
	assert_eq!(true_state.oom_killed, Some(true));
	assert_eq!(false_state.oom_killed, Some(false));
}

#[test]
fn container_state_oom_killed_unknown_values_preserve_state() {
	for json in [
		r#"{"Status":"exited","ExitCode":137}"#,
		r#"{"OOMKilled":null}"#,
		r#"{"Status":"exited","ExitCode":137,"OOMKilled":"yes"}"#,
		r#"{"OOMKilled":1}"#,
	] {
		let state: ContainerState = serde_json::from_str(json).unwrap();
		assert_eq!(state.oom_killed, None, "input: {json}");
		if json.contains("yes") {
			assert_eq!(state.status.as_deref(), Some("exited"));
			assert_eq!(state.exit_code, Some(137));
		}
	}
}

#[test]
fn container_inspect_memory_limit_unknown_values_preserve_state() {
	for (host_config, expected) in [
		(r#"{"Memory":33554432}"#, Some(33_554_432)),
		(r#"{}"#, None),
		(r#"{"Memory":null}"#, None),
		(r#"{"Memory":"32m"}"#, None),
		(r#"{"Memory":1.5}"#, None),
	] {
		let json = format!(r#"{{"HostConfig":{host_config},"State":{{"ExitCode":137}}}}"#);
		let inspect: ContainerInspect = serde_json::from_str(&json).unwrap();
		assert_eq!(
			inspect.host_config.unwrap().memory,
			expected,
			"input: {json}"
		);
		assert_eq!(inspect.state.unwrap().exit_code, Some(137), "input: {json}");
	}
}

#[test]
fn container_inspect_missing_fields_default() {
	let json = r#"{}"#;
	let ci: ContainerInspect = serde_json::from_str(json).unwrap();
	assert!(ci.state.is_none());
	assert!(ci.config.is_none());
	assert!(ci.network_settings.is_none());
}

#[test]
fn has_healthcheck_true_for_image_inherited() {
	let json = r#"{
		"Config": { "Healthcheck": { "Test": ["CMD-SHELL", "curl -f http://localhost || exit 1"] } }
	}"#;
	let ci: ContainerInspect = serde_json::from_str(json).unwrap();
	assert!(ci.config.unwrap().has_healthcheck());
}

#[test]
fn has_healthcheck_false_when_disabled_with_none() {
	let json = r#"{ "Config": { "Healthcheck": { "Test": ["NONE"] } } }"#;
	let ci: ContainerInspect = serde_json::from_str(json).unwrap();
	assert!(!ci.config.unwrap().has_healthcheck());
}

#[test]
fn has_healthcheck_false_when_absent() {
	let json = r#"{ "Config": {} }"#;
	let ci: ContainerInspect = serde_json::from_str(json).unwrap();
	assert!(!ci.config.unwrap().has_healthcheck());
}

/// The effective timing an inspect reports is read as it is: the interval and
/// start period in nanoseconds and the retries as a count. A field the
/// container does not set is zero, and so is a field Podman sends as null.
#[test]
fn healthcheck_timing_is_read_from_the_inspect_and_is_zero_when_absent() {
	let json = r#"{ "Config": { "Healthcheck": { "Test": ["CMD", "true"], "Interval": 30000000000, "Retries": 5, "StartPeriod": null } } }"#;
	let ci: ContainerInspect = serde_json::from_str(json).unwrap();
	let hc = ci.config.unwrap().healthcheck.unwrap();
	assert_eq!(hc.interval, 30_000_000_000);
	assert_eq!(hc.retries, 5);
	assert_eq!(hc.start_period, 0);
	let bare: ContainerInspect =
		serde_json::from_str(r#"{ "Config": { "Healthcheck": { "Test": ["CMD", "true"] } } }"#)
			.unwrap();
	let hc = bare.config.unwrap().healthcheck.unwrap();
	assert_eq!((hc.interval, hc.retries, hc.start_period), (0, 0, 0));
}

#[test]
fn has_healthcheck_false_when_test_null() {
	let json = r#"{ "Config": { "Healthcheck": { "Test": null } } }"#;
	let ci: ContainerInspect = serde_json::from_str(json).unwrap();
	assert!(!ci.config.unwrap().has_healthcheck());
}

#[test]
fn top_response_deserialize() {
	let json = r#"{"Titles": ["PID", "CMD"], "Processes": [["1", "bash"]]}"#;
	let tr: TopResponse = serde_json::from_str(json).unwrap();
	assert_eq!(tr.titles.unwrap(), vec!["PID", "CMD"]);
	assert_eq!(tr.processes.unwrap(), vec![vec!["1", "bash"]]);
}

#[test]
fn container_list_entry_default_fields() {
	let json = r#"{"Names": ["/mycontainer"], "Image": "nginx", "Status": "running", "Ports": []}"#;
	let entry: ContainerListEntry = serde_json::from_str(json).unwrap();
	assert_eq!(entry.names, vec!["/mycontainer"]);
	assert_eq!(entry.image, "nginx");
	assert_eq!(entry.status, "running");
}

#[test]
fn container_list_entry_null_vec_fields() {
	let json = r#"{"Names": null, "Image": "alpine", "Status": "exited", "Ports": null}"#;
	let entry: ContainerListEntry = serde_json::from_str(json).unwrap();
	assert!(entry.names.is_empty());
	assert!(entry.ports.is_empty());
}
