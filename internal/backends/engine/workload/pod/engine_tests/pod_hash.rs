use super::*;

/// Adding a port changes the pod's hash; changing the service's command does
/// not.
#[tokio::test]
#[cfg(unix)]
async fn pod_hash_changes_with_a_port_and_not_with_a_command() {
	let yaml_base = r#"
x-podman-pod: true
services:
  web:
    image: nginx
"#;
	let file_base = parse_str(yaml_base).unwrap();
	let base_ports = vec![crate::ports::parse_ports(&file_base.services["web"].ports).unwrap()];

	let yaml_with_port = r#"
x-podman-pod: true
services:
  web:
    image: nginx
    ports: ["8080:80"]
"#;
	let file_with_port = parse_str(yaml_with_port).unwrap();
	let with_port_ports =
		vec![crate::ports::parse_ports(&file_with_port.services["web"].ports).unwrap()];

	let yaml_with_command = r#"
x-podman-pod: true
services:
  web:
    image: nginx
    command: ["nginx", "-g", "daemon off;"]
"#;
	let file_with_command = parse_str(yaml_with_command).unwrap();
	let with_command_ports =
		vec![crate::ports::parse_ports(&file_with_command.services["web"].ports).unwrap()];

	let base = crate::engine::pod::pod_config_hash(&base_ports, &file_base, "proj");
	let with_port = crate::engine::pod::pod_config_hash(&with_port_ports, &file_with_port, "proj");
	let with_command =
		crate::engine::pod::pod_config_hash(&with_command_ports, &file_with_command, "proj");

	assert_ne!(base, with_port, "adding a port must change the pod hash");
	assert_eq!(
		base, with_command,
		"changing the service command must NOT change the pod hash"
	);
}

/// When the recorded hash differs from the new one, the pod is recreated:
/// `DELETE /pods/{name}?force=true` then `POST /pods/create`.
#[tokio::test]
#[cfg(unix)]
async fn pod_is_recreated_when_the_hash_differs() {
	let fake = pod_up_fake_with_existing(Some("wrong-hash"));
	let engine = engine_for(&fake, "proj");
	let yaml = r#"
x-podman-pod: true
services:
  web:
    image: nginx
"#;
	let file = parse_str(yaml).unwrap();
	engine.up(&file).await.expect("up must succeed");

	let requests = fake.requests.lock().unwrap().clone();
	let deleted_pod = requests
		.iter()
		.any(|r| r.starts_with("DELETE") && r.contains("/pods/proj") && r.contains("force=true"));
	let created_pod = requests
		.iter()
		.any(|r| r.starts_with("POST") && r.contains("/pods/create"));
	assert!(
		deleted_pod && created_pod,
		"a pod with a mismatching hash must be removed and recreated; requests: {requests:?}"
	);
}

/// When the recorded hash matches, the engine does NOT re-create the pod.
#[tokio::test]
#[cfg(unix)]
async fn pod_is_reused_when_the_hash_matches() {
	// Compute the expected hash for this compose file and feed it back as
	// the recorded hash so the engine reuses the pod.
	let yaml = r#"
x-podman-pod: true
services:
  web:
    image: nginx
    ports: ["8080:80"]
"#;
	let file = parse_str(yaml).unwrap();
	let expected = crate::engine::pod::pod_config_hash(
		&[crate::ports::parse_ports(&file.services["web"].ports).unwrap()],
		&file,
		"proj",
	);
	let fake = pod_up_fake_with_existing(Some(&expected));
	let engine = engine_for(&fake, "proj");
	engine.up(&file).await.expect("up must succeed");

	let requests = fake.requests.lock().unwrap().clone();
	let deleted_pod = requests
		.iter()
		.any(|r| r.starts_with("DELETE") && r.contains("/pods/proj") && r.contains("force=true"));
	let created_pod = requests
		.iter()
		.filter(|r| r.starts_with("POST") && r.contains("/pods/create"))
		.count();
	let inspected_pod = requests
		.iter()
		.filter(|r| r.starts_with("GET") && r.contains("/pods/") && r.contains("/json"))
		.count();
	assert!(
		!deleted_pod,
		"a matching-hash pod must not be removed; requests: {requests:?}"
	);
	assert_eq!(
		created_pod, 0,
		"a matching-hash pod must NOT be created again, but a recreate would also POST; requests: {requests:?}"
	);
	assert!(
		inspected_pod >= 1,
		"the engine must inspect the pod to read its hash before deciding; requests: {requests:?}"
	);
}

/// The hash `podup` put on a pod before the network options existed, for the
/// project in the test below (computed by the code of `develop` at 5182503d, and
/// by hand from its definition: SHA-256 over the tag and the canonical JSON of
/// ports, networks, hosts, user namespace, network mode and shared memory). A
/// pod created by that release must be reused, not recreated, by a build that
/// knows about network options when the file asks for none.
const HASH_FROM_BEFORE_NETWORK_OPTIONS: &str =
	"e4c5d2b3ca09445ce5d9d395637691b8eae2acd68f4b7ec9a4351e39d7a69d07";

const PROJECT_WITHOUT_OPTIONS: &str = r#"
x-podman-pod: true
services:
  a:
    image: nginx
    networks: [n]
  b:
    image: nginx
    networks: [n]
networks:
  n: {}
"#;

#[test]
fn a_project_without_network_options_keeps_the_hash_an_older_pod_carries() {
	let file = parse_str(PROJECT_WITHOUT_OPTIONS).unwrap();
	let ports = vec![Vec::new(), Vec::new()];
	assert_eq!(
		crate::engine::pod::pod_config_hash(&ports, &file, "proj"),
		HASH_FROM_BEFORE_NETWORK_OPTIONS
	);
}

#[tokio::test]
#[cfg(unix)]
async fn a_pod_made_before_the_network_options_is_not_recreated() {
	let file = parse_str(PROJECT_WITHOUT_OPTIONS).unwrap();
	let fake = pod_up_fake_with_existing(Some(HASH_FROM_BEFORE_NETWORK_OPTIONS));
	let engine = engine_for(&fake, "proj");
	engine.up(&file).await.expect("up must succeed");

	let requests = fake.requests.lock().unwrap().clone();
	assert!(
		!requests
			.iter()
			.any(|r| r.starts_with("DELETE") && r.contains("/pods/proj")),
		"the pod was removed: {requests:?}"
	);
	assert_eq!(
		requests
			.iter()
			.filter(|r| r.starts_with("POST") && r.contains("/pods/create"))
			.count(),
		0,
		"the pod was created again: {requests:?}"
	);
}

/// The MAC address of a service's attachment to a network is fixed when the pod
/// is created, so a change to it changes the pod's hash.
#[test]
fn a_mac_address_on_a_network_changes_the_pod_hash() {
	let plain = parse_str(
		"x-podman-pod: true\nservices:\n  web:\n    image: nginx\n    networks: [front]\nnetworks:\n  front:\n",
	)
	.unwrap();
	let with_mac = parse_str(
		"x-podman-pod: true\nservices:\n  web:\n    image: nginx\n    networks:\n      front:\n        mac_address: \"02:42:ac:11:00:02\"\nnetworks:\n  front:\n",
	)
	.unwrap();
	assert_ne!(
		crate::engine::pod::pod_config_hash(&[], &plain, "proj"),
		crate::engine::pod::pod_config_hash(&[], &with_mac, "proj")
	);
}

/// An external network attached under another name is a different attachment,
/// so the pod's hash changes with the name.
#[test]
fn an_external_network_under_another_name_changes_the_pod_hash() {
	let named_front = parse_str(
		"x-podman-pod: true\nservices:\n  web:\n    image: nginx\n    networks: [front]\nnetworks:\n  front:\n    external: true\n    name: front\n",
	)
	.unwrap();
	let named_other = parse_str(
		"x-podman-pod: true\nservices:\n  web:\n    image: nginx\n    networks: [front]\nnetworks:\n  front:\n    external: true\n    name: other\n",
	)
	.unwrap();
	assert_ne!(
		crate::engine::pod::pod_config_hash(&[], &named_front, "proj"),
		crate::engine::pod::pod_config_hash(&[], &named_other, "proj")
	);
}

/// Aliases are one set: a name given twice is the same alias, so the pod's hash
/// does not change and the pod is not recreated for it.
#[test]
fn a_repeated_alias_does_not_change_the_pod_hash() {
	let once = parse_str(
		"x-podman-pod: true\nservices:\n  web:\n    image: nginx\n    networks:\n      front:\n        aliases: [api]\nnetworks:\n  front:\n",
	)
	.unwrap();
	let twice = parse_str(
		"x-podman-pod: true\nservices:\n  web:\n    image: nginx\n    networks:\n      front:\n        aliases: [api, api]\nnetworks:\n  front:\n",
	)
	.unwrap();
	assert_eq!(
		crate::engine::pod::pod_config_hash(&[], &once, "proj"),
		crate::engine::pod::pod_config_hash(&[], &twice, "proj")
	);
}
