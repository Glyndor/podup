//! The default network entry checks: an option that the filter cannot keep is refused by name,
//! and the entries it can keep are accepted.

use super::{accepts, error_of, with_service_keys};

#[test]
fn a_default_network_entry_that_sets_an_ipv4_address_is_refused_by_name() {
	let error = error_of(&with_service_keys(
		"    networks:\n      default:\n        ipv4_address: 172.20.0.5\n",
	));
	assert!(
		error.contains(
			"service 'app' x-podup-ingress: the default network entry sets ipv4_address, which the filter cannot keep"
		),
		"{error}"
	);
}

#[test]
fn every_other_option_of_a_default_network_entry_is_refused_by_name() {
	let options = [
		("aliases", "        aliases: [api]\n"),
		("ipv6_address", "        ipv6_address: \"fd00::5\"\n"),
		(
			"link_local_ips",
			"        link_local_ips: [\"169.254.0.9\"]\n",
		),
		("priority", "        priority: 1\n"),
		(
			"mac_address",
			"        mac_address: \"02:42:ac:11:00:05\"\n",
		),
		(
			"driver_opts",
			"        driver_opts:\n          mtu: \"1400\"\n",
		),
		("gw_priority", "        gw_priority: 1\n"),
		("interface_name", "        interface_name: eth1\n"),
	];
	for (key, line) in options {
		let error = error_of(&with_service_keys(&format!(
			"    networks:\n      default:\n{line}"
		)));
		assert!(
			error.contains(&format!(
				"the default network entry sets {key}, which the filter cannot keep"
			)),
			"{key}: {error}"
		);
	}
}

#[test]
fn a_default_network_entry_with_an_alias_beside_another_network_is_accepted() {
	accepts(&with_service_keys(
		"    networks:\n      default:\n        aliases:\n          - api\n      backend:\n",
	));
}

#[test]
fn a_default_network_entry_with_empty_link_local_ips_is_accepted() {
	accepts(&with_service_keys(
		"    networks:\n      default:\n        link_local_ips: []\n",
	));
}
