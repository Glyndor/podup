//! An edit to the allowed destinations changes the proxy's hash and leaves the
//! application's hash where it was.

use super::*;

/// The loaded file of one declaration, with its proxies generated.
fn loaded(host: &str) -> crate::compose::types::ComposeFile {
	let yaml = format!(
		"services:\n  app:\n    image: nginx:1.27\n    networks: [inside]\n    x-podup-egress:\n      - host: {host}\nnetworks:\n  inside:\n    internal: true\n"
	);
	let mut file = parse_str(&yaml).unwrap();
	crate::compose::normalize_default_network(&mut file);
	crate::compose::egress::add_proxies(&mut file).unwrap();
	file
}

#[test]
fn a_rules_only_edit_keeps_the_application_hash_and_changes_the_proxy_hash() {
	let before = loaded("one.example");
	let after = loaded("two.example");
	assert_eq!(hash_of(&before, "app"), hash_of(&after, "app"));
	assert_ne!(
		hash_of(&before, "app-egress"),
		hash_of(&after, "app-egress")
	);
}

#[test]
fn a_change_to_the_networks_the_list_generates_still_changes_the_application_hash() {
	let before = loaded("one.example");
	let mut after = loaded("one.example");
	after.services.get_mut("app").unwrap().networks = Default::default();
	assert_ne!(hash_of(&before, "app"), hash_of(&after, "app"));
}
