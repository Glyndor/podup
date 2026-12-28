//! The filter's policy and its networks, as a load and a reload write them:
//! the publish port the filter writes, the author's own entries on the filter,
//! and a network of the filter emptied by hand.

use super::add_ingress;
use super::reload_tests::{as_config_output, load, project, refusal, text, ONE_SERVICE};

#[test]
fn the_publish_port_is_the_public_port_the_generated_policy_writes() {
	for (publish, port) in [
		("127.0.0.1:8080", "8080"),
		("127.0.0.1:18092", "18092"),
		("127.0.0.1:443", "443"),
		("[::1]:8443", "8443"),
	] {
		let dir = project();
		let file = load(&ONE_SERVICE.replace("127.0.0.1:8080", publish), &dir);
		let text = file.configs["ingress-app"]
			.content
			.as_deref()
			.expect("the policy is inline");
		let line = format!("public-port {port}");
		assert!(text.lines().any(|found| found == line), "{publish}: {text}");
	}
}

#[test]
fn an_owner_with_no_networks_of_its_own_joins_its_inbound_network_alone() {
	let dir = project();
	let file = load(&ONE_SERVICE.replace("    networks: [inside]\n", ""), &dir);
	assert_eq!(
		file.services["app"].networks.names(),
		["ingress-in-app".to_string()]
	);
}

#[test]
fn an_author_condition_on_the_filter_survives_a_reload() {
	let dir = project();
	let yaml = ONE_SERVICE.replace(
		"    networks: [inside]\n",
		"    networks: [inside]\n    depends_on:\n      app-ingress:\n        condition: service_healthy\n",
	);
	let mut file = load(&yaml, &dir);
	add_ingress(&mut file, dir.path()).expect("the reload is accepted");
	assert!(text(&file.services["app"].depends_on).contains("service_healthy"));
}

#[test]
fn a_network_of_the_filter_emptied_by_hand_is_refused_on_reload() {
	let dir = project();
	let mut file = load(ONE_SERVICE, &dir);
	as_config_output(&mut file);
	file.networks["ingress-in-app"] = None;
	let error = refusal(&mut file, &dir);
	assert!(
		error.contains("'ingress-in-app' in the file differs"),
		"{error}"
	);
}
