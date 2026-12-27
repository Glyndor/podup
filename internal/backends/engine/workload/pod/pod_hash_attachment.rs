//! The pod hash follows what the pod attaches its networks with: the network
//! a declared name resolves to, and the addresses a service asks of one.

use crate::compose::parse_str;

fn pod_hash(yaml: &str) -> String {
	let file = parse_str(yaml).unwrap();
	let ports = vec![crate::ports::parse_ports(&file.services["web"].ports).unwrap()];
	crate::engine::pod::pod_config_hash(&ports, &file, "proj")
}

const PLAIN: &str = "x-podman-pod: true\nservices:\n  web:\n    image: nginx\n    networks: [front]\nnetworks:\n  front: {}\n";

/// A network the file names differently is a different network for the pod.
#[test]
fn a_network_renamed_in_the_file_changes_the_pod_hash() {
	let renamed = "x-podman-pod: true\nservices:\n  web:\n    image: nginx\n    networks: [front]\nnetworks:\n  front:\n    name: isolated\n";
	assert_ne!(
		pod_hash(PLAIN),
		pod_hash(renamed),
		"a renamed network must recreate the pod"
	);
}

/// Naming a network with the name it already has is no change, so the hash
/// of a project that does so stays what it was.
#[test]
fn naming_a_network_with_its_default_name_keeps_the_pod_hash() {
	let default_name = "x-podman-pod: true\nservices:\n  web:\n    image: nginx\n    networks: [front]\nnetworks:\n  front:\n    name: proj_front\n";
	assert_eq!(pod_hash(PLAIN), pod_hash(default_name));
}

/// An alias a service asks of a network is put on the pod's attachment, so it
/// changes the pod's hash.
#[test]
fn an_alias_on_a_network_changes_the_pod_hash() {
	let aliased = "x-podman-pod: true\nservices:\n  web:\n    image: nginx\n    networks:\n      front:\n        aliases: [api]\nnetworks:\n  front: {}\n";
	assert_ne!(
		pod_hash(PLAIN),
		pod_hash(aliased),
		"an alias must recreate the pod"
	);
}

/// A static address a service asks of a network is fixed at create time.
#[test]
fn an_address_on_a_network_changes_the_pod_hash() {
	let addressed = "x-podman-pod: true\nservices:\n  web:\n    image: nginx\n    networks:\n      front:\n        ipv4_address: 10.5.0.7\nnetworks:\n  front: {}\n";
	assert_ne!(
		pod_hash(PLAIN),
		pod_hash(addressed),
		"a static address must recreate the pod"
	);
}

/// An IPv6 address a service asks of a network is fixed at create time as well,
/// so it changes the pod's hash as an IPv4 address does.
#[test]
fn an_ipv6_address_on_a_network_changes_the_pod_hash() {
	let addressed = "x-podman-pod: true\nservices:\n  web:\n    image: nginx\n    networks:\n      front:\n        ipv6_address: \"2001:db8::7\"\nnetworks:\n  front:\n    enable_ipv6: true\n";
	assert_ne!(
		pod_hash(PLAIN),
		pod_hash(addressed),
		"a static IPv6 address must recreate the pod"
	);
}

/// The aliases a service asks of a network are one set: their order in the file
/// does not change the pod's hash.
#[test]
fn the_order_of_a_services_aliases_does_not_change_the_pod_hash() {
	let web_api = "x-podman-pod: true\nservices:\n  web:\n    image: nginx\n    networks:\n      front:\n        aliases: [web, api]\nnetworks:\n  front: {}\n";
	let api_web = "x-podman-pod: true\nservices:\n  web:\n    image: nginx\n    networks:\n      front:\n        aliases: [api, web]\nnetworks:\n  front: {}\n";
	assert_eq!(
		pod_hash(web_api),
		pod_hash(api_web),
		"reordered aliases must not recreate the pod"
	);
}

/// The networks a file declares are one set: the order they are written in does
/// not change the pod's hash.
#[test]
fn the_order_of_the_networks_a_file_declares_does_not_change_the_pod_hash() {
	let front_back = "x-podman-pod: true\nservices:\n  web:\n    image: nginx\n    networks: [front, back]\nnetworks:\n  front:\n    name: iso_a\n  back:\n    name: iso_b\n";
	let back_front = "x-podman-pod: true\nservices:\n  web:\n    image: nginx\n    networks: [back, front]\nnetworks:\n  back:\n    name: iso_b\n  front:\n    name: iso_a\n";
	assert_eq!(
		pod_hash(front_back),
		pod_hash(back_front),
		"reordered networks must not recreate the pod"
	);
}
