use crate::parse_str;

/// The message the load of the file gives for `yaml`; the file must not load.
/// It is read through the path the commands take.
fn refusal(yaml: &str) -> String {
	let dir = tempfile::tempdir().unwrap();
	let path = dir.path().join("compose.yaml");
	std::fs::write(&path, yaml).unwrap();
	match crate::compose::parse_files_with_env_files(std::slice::from_ref(&path), &[]) {
		Ok(_) => panic!("the file must be refused: {yaml}"),
		Err(error) => error.to_string(),
	}
}

const JOB: &str = "x-podman-pod: true\nservices:\n  web:\n    image: nginx\n    networks: [n]\njobs:\n  nightly:\n    image: backup\n    triggers: {manual: true}\n    networks:\n      n:\n        ipv4_address: 10.5.0.9\nnetworks:\n  n: {}\n";

#[test]
fn a_job_address_on_a_network_is_refused_naming_the_job_network_and_field() {
	let message = refusal(JOB);
	assert!(message.contains("job 'nightly'"), "{message}");
	assert!(message.contains("networks.n.ipv4_address"), "{message}");
	assert!(message.contains("put it on the service"), "{message}");
}

#[test]
fn an_init_step_alias_is_refused_naming_the_step() {
	let yaml = "x-podman-pod: true\nservices:\n  web:\n    image: nginx\n    networks: [n]\n    pre_start:\n      - command: init\n        networks:\n          n:\n            aliases: [api]\nnetworks:\n  n: {}\n";
	let message = refusal(yaml);
	assert!(
		message.contains("init step 'web/pre_start[1]'"),
		"{message}"
	);
	assert!(message.contains("networks.n.aliases"), "{message}");
}

#[test]
fn a_job_interface_name_is_refused() {
	let yaml = JOB.replace("ipv4_address: 10.5.0.9", "interface_name: eth7");
	let message = refusal(&yaml);
	assert!(message.contains("networks.n.interface_name"), "{message}");
}

#[test]
fn a_job_address_is_accepted_without_pod_mode() {
	let yaml = JOB.replace("x-podman-pod: true\n", "");
	assert!(parse_str(&yaml).is_ok());
}

#[test]
fn a_service_address_is_accepted_in_pod_mode() {
	let yaml = "x-podman-pod: true\nservices:\n  web:\n    image: nginx\n    networks:\n      n:\n        ipv4_address: 10.5.0.7\nnetworks:\n  n: {}\n";
	assert!(parse_str(yaml).is_ok());
}
