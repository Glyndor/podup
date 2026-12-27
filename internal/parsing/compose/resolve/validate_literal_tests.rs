use crate::compose::validate_config_uninterpolated;
use crate::parse_str_raw;

/// What `config` says of `yaml`: the load of the file refuses it, or `None` when
/// it loads. The file is read through the path the commands take, which runs the
/// load-time checks that `parse_str` does not.
fn loaded(yaml: &str) -> Option<String> {
	let dir = tempfile::tempdir().unwrap();
	let path = dir.path().join("compose.yaml");
	std::fs::write(&path, yaml).unwrap();
	crate::compose::parse_files_with_env_files(std::slice::from_ref(&path), &[])
		.err()
		.map(|error| error.to_string())
}

/// What `config --no-interpolate` says of `yaml`, or `None` when it passes.
fn literal(yaml: &str) -> Option<String> {
	let file = parse_str_raw(yaml).expect("the fixture deserializes");
	validate_config_uninterpolated(&file)
		.err()
		.map(|error| error.to_string())
}

fn web(lines: &str) -> String {
	format!("services:\n  web:\n    image: nginx\n{lines}")
}

#[test]
fn a_service_target_is_refused_literally_and_skipped_with_a_placeholder() {
	for field in ["network_mode", "pid", "ipc"] {
		let yaml = web(&format!("    {field}: service:ghost\n"));
		assert!(loaded(&yaml).is_some(), "{field}");
		assert!(literal(&yaml).is_some(), "{field}");
		let placeholder = web(&format!("    {field}: service:${{PEER}}\n"));
		assert!(literal(&placeholder).is_none(), "{field}");
	}
}

#[test]
fn a_volume_target_is_refused_literally_and_skipped_with_a_placeholder() {
	let yaml = web("    volumes: ['./data:']\n");
	assert!(loaded(&yaml).is_some());
	assert!(literal(&yaml).is_some());
	assert!(literal(&web("    volumes: ['./data:${TARGET}']\n")).is_none());
}

#[test]
fn a_host_range_in_pod_mode_is_refused_literally_and_skipped_with_a_placeholder() {
	let pod = |ports: &str| {
		format!(
			"x-podman-pod: true\n{}",
			web(&format!("    ports: ['{ports}']\n"))
		)
	};
	assert!(loaded(&pod("127.0.0.1:8000-8001:80")).is_some());
	assert!(literal(&pod("127.0.0.1:8000-8001:80")).is_some());
	assert!(literal(&pod("${HOST_IP}:8000-8001:80")).is_none());
}

#[test]
fn an_undefined_dependency_gives_the_same_message_as_config() {
	let yaml = web("    depends_on: [nope]\n");
	let config_message = loaded(&yaml).expect("config refuses an undefined dependency");
	assert_eq!(literal(&yaml).as_deref(), Some(config_message.as_str()));
}

#[test]
fn network_mode_with_networks_is_refused_literally_and_skipped_with_a_placeholder() {
	let yaml = "services:\n  web:\n    image: nginx\n    network_mode: host\n    networks: [n]\nnetworks:\n  n: {}\n";
	assert!(loaded(yaml).is_some());
	assert!(literal(yaml).is_some());
	let placeholder = yaml.replace("network_mode: host", "network_mode: ${MODE}");
	assert!(literal(&placeholder).is_none());
}

#[test]
fn memory_and_cpu_values_are_refused_literally_and_skipped_with_a_placeholder() {
	let memory = web("    mem_limit: lots\n");
	assert!(loaded(&memory).is_some());
	assert!(literal(&memory).is_some());
	assert!(literal(&web("    mem_limit: ${MEM}\n")).is_none());
	let cpu = web("    cpus: '1.5'\n    cpu_period: 100000\n");
	assert!(loaded(&cpu).is_some());
	assert!(literal(&cpu).is_some());
	assert!(literal(&web("    cpus: ${CPUS}\n    cpu_period: 100000\n")).is_none());
}

#[test]
fn scale_and_replicas_that_disagree_are_refused_literally() {
	// A count is a number and has no placeholder form, so there is no skip case.
	let yaml = web("    scale: 2\n    deploy:\n      replicas: 3\n");
	assert!(loaded(&yaml).is_some());
	assert!(literal(&yaml).is_some());
}

#[test]
fn config_and_no_interpolate_give_the_same_message_for_a_literal_value() {
	let yaml = web("    network_mode: service:ghost\n");
	let config_message = loaded(&yaml).expect("config refuses it");
	assert_eq!(literal(&yaml).as_deref(), Some(config_message.as_str()));
}
