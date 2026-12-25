//! The route an init step gets when its service declares `x-podup-egress`.

use super::mod_tests::{env_list, load, network_names};
use crate::compose::types::{ComposeFile, DependsOn, Service};

const SAME_LIST_STEP: &str = "services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - host: example.com\n    pre_start:\n      - image: y\n        x-podup-egress:\n          - host: example.com\nnetworks:\n  inside:\n    internal: true\n";

const PLAIN_STEP: &str = "services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - host: example.com\n    pre_start:\n      - image: y\nnetworks:\n  inside:\n    internal: true\n";

fn the_step(file: &ComposeFile) -> &Service {
	&file.services["app"].pre_start[0]
}

fn depends_on_names(svc: &Service) -> Vec<String> {
	match &svc.depends_on {
		DependsOn::Map(map) => map.keys().cloned().collect(),
		_ => Vec::new(),
	}
}

/// A step that declares the same list as its service joins the owner's internal
/// network, waits for the proxy, and gets the proxy variables, as the service does.
#[test]
fn a_same_list_init_step_joins_the_inbound_network_and_uses_the_proxy() {
	let file = load(SAME_LIST_STEP);
	let step = the_step(&file);
	assert_eq!(network_names(step), ["egress-in-app"]);
	assert_eq!(depends_on_names(step), ["app-egress"]);
	assert!(
		env_list(step).contains(&"HTTPS_PROXY=http://app-egress:3128".to_string()),
		"{:?}",
		env_list(step)
	);
}

/// A plain step, with no list of its own, joins the same inbound network but gets
/// no proxy variables: it has no route out, and it is not on the default network.
#[test]
fn a_plain_init_step_joins_the_inbound_network_and_has_no_route_out() {
	let file = load(PLAIN_STEP);
	let step = the_step(&file);
	assert_eq!(network_names(step), ["egress-in-app"]);
	let proxy_variables = [
		"HTTP_PROXY",
		"http_proxy",
		"HTTPS_PROXY",
		"https_proxy",
		"NO_PROXY",
		"no_proxy",
	];
	let set: Vec<String> = match &step.environment {
		crate::compose::types::EnvVars::List(entries) => entries.clone(),
		_ => Vec::new(),
	};
	for var in proxy_variables {
		assert!(
			!set.iter().any(|e| e.starts_with(&format!("{var}="))),
			"{var} must not be set on a plain step: {set:?}"
		);
	}
}

/// Loading the file again keeps the steps exactly as the first load made them.
#[test]
fn init_step_wiring_is_stable_across_reloads() {
	let mut file = load(SAME_LIST_STEP);
	let once = serde_yaml::to_string(&file).unwrap();
	super::add_proxies(&mut file).unwrap();
	assert_eq!(serde_yaml::to_string(&file).unwrap(), once);
}

const OWN_NETWORKS_STEP: &str = "services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - host: example.com\n    pre_start:\n      - image: y\n        networks: [inside]\n        x-podup-egress:\n          - host: example.com\nnetworks:\n  inside:\n    internal: true\n";

/// A step that declares the same list and names its own networks is not attached to
/// the proxy: it keeps `inside`, gets no proxy variables and no dependency on the proxy,
/// so it has no route out. Leaving its networks out routes it through the proxy.
#[test]
fn a_same_list_step_with_its_own_networks_is_not_attached_to_the_proxy() {
	let file = load(OWN_NETWORKS_STEP);
	let step = the_step(&file);
	assert_eq!(network_names(step), ["inside"]);
	assert!(
		depends_on_names(step).is_empty(),
		"{:?}",
		depends_on_names(step)
	);
	let set: Vec<String> = match &step.environment {
		crate::compose::types::EnvVars::List(entries) => entries.clone(),
		_ => Vec::new(),
	};
	assert!(!set.iter().any(|e| e.contains("_PROXY=")), "{set:?}");
}

/// A plain step survives a second load byte for byte.
#[test]
fn a_plain_init_step_is_unchanged_by_a_second_load() {
	let mut file = load(PLAIN_STEP);
	let once = serde_yaml::to_string(&file).unwrap();
	super::add_proxies(&mut file).expect("the second load is accepted");
	assert_eq!(serde_yaml::to_string(&file).unwrap(), once);
}

const TCP_ONLY_STEP: &str = "services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - tcp: \"db.example:5432\"\n    pre_start:\n      - image: y\n        x-podup-egress:\n          - tcp: \"db.example:5432\"\nnetworks:\n  inside:\n    internal: true\n";

/// A tcp-only declaration has no `host` entry, so the proxy variables are not set on
/// the owner; a same-list step follows the owner and gets none of the six.
#[test]
fn a_tcp_only_same_list_step_gets_no_proxy_variables() {
	let file = load(TCP_ONLY_STEP);
	let step = the_step(&file);
	assert_eq!(network_names(step), ["egress-in-app"]);
	let set: Vec<String> = match &step.environment {
		crate::compose::types::EnvVars::List(entries) => entries.clone(),
		_ => Vec::new(),
	};
	for var in [
		"HTTP_PROXY",
		"http_proxy",
		"HTTPS_PROXY",
		"https_proxy",
		"NO_PROXY",
		"no_proxy",
	] {
		assert!(
			!set.iter().any(|e| e.starts_with(&format!("{var}="))),
			"{set:?}"
		);
	}
}

/// A service's no-proxy list names the services that share its network, and an init
/// step is not one of them: the step belongs to `db`, which is listed.
#[test]
fn a_peers_init_step_is_not_listed_in_the_owners_no_proxy() {
	let file = load(
		"services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - host: example.com\n  db:\n    image: x\n    networks: [inside]\n    pre_start:\n      - image: y\n        networks: [inside]\nnetworks:\n  inside:\n    internal: true\n",
	);
	let no_proxy: Vec<String> = env_list(&file.services["app"])
		.into_iter()
		.filter(|e| e.starts_with("NO_PROXY="))
		.collect();
	assert_eq!(no_proxy, ["NO_PROXY=localhost,127.0.0.1,::1,db"]);
}

/// A service without networks is on `default`, which the declaring service loses, so
/// it is not a direct peer: the no-proxy list names only the services it shares a network with.
#[test]
fn a_service_that_shares_no_network_after_the_load_is_not_a_no_proxy_peer() {
	let file = load("services:\n  app:\n    image: x\n    x-podup-egress:\n      - host: example.com\n  web:\n    image: x\n");
	let no_proxy: Vec<String> = env_list(&file.services["app"])
		.into_iter()
		.filter(|e| e.starts_with("NO_PROXY="))
		.collect();
	assert_eq!(no_proxy, ["NO_PROXY=localhost,127.0.0.1,::1"]);
}
