//! Validation of `x-podup-egress`.

use crate::compose::types::ComposeFile;
use crate::parse_str;

fn validate_str(yaml: &str) -> crate::error::Result<()> {
	let mut file: ComposeFile = parse_str(yaml).unwrap();
	// Mirror the CLI: synthesize the implicit default network before validating.
	crate::compose::normalize_default_network(&mut file);
	super::validate(&file)
}

fn egress_file(list: &str) -> String {
	format!(
		"services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n{list}networks:\n  inside:\n    internal: true\n"
	)
}

fn egress_error(yaml: &str) -> String {
	validate_str(yaml)
		.expect_err("the declaration must be rejected")
		.to_string()
}

#[test]
fn accepted_egress_declaration_passes() {
	let yaml = egress_file(
		"      - host: \"*.example.com\"\n        ports: [443]\n      - host: 203.0.113.1\n        ports: [5432]\n      - tcp: \"[2001:db8::1]:443\"\n      - tcp: \"api.example.com:8443\"\n",
	);
	validate_str(&yaml).unwrap();
}

#[test]
fn egress_entry_with_both_host_and_tcp_is_rejected() {
	let err = egress_error(&egress_file(
		"      - host: a.example.com\n        tcp: \"a.example.com:443\"\n",
	));
	assert!(err.contains("service 'app' x-podup-egress[0]"), "{err}");
	assert!(err.contains("not both"), "{err}");
}

#[test]
fn egress_entry_with_neither_host_nor_tcp_is_rejected() {
	let err = egress_error(&egress_file("      - ports: [443]\n"));
	assert!(err.contains("set one of host or tcp"), "{err}");
}

#[test]
fn egress_entry_with_only_private_is_rejected() {
	let err = egress_error(&egress_file("      - private: true\n"));
	assert!(err.contains("set one of host or tcp"), "{err}");
}

#[test]
fn egress_ports_with_tcp_is_rejected() {
	let err = egress_error(&egress_file(
		"      - tcp: \"a.example.com:443\"\n        ports: [443]\n",
	));
	assert!(err.contains("ports is only allowed with host"), "{err}");
}

#[test]
fn egress_port_zero_is_rejected() {
	let err = egress_error(&egress_file(
		"      - host: a.example.com\n        ports: [0]\n",
	));
	assert!(err.contains("has 0"), "{err}");
}

#[test]
fn egress_tcp_without_a_port_is_rejected() {
	let err = egress_error(&egress_file("      - tcp: a.example.com\n"));
	assert!(err.contains("must be host:port"), "{err}");
	assert!(err.contains("a.example.com"), "{err}");
}

#[test]
fn egress_tcp_port_zero_is_rejected() {
	let err = egress_error(&egress_file("      - tcp: \"a.example.com:0\"\n"));
	assert!(err.contains("has port"), "{err}");
}

#[test]
fn egress_host_with_bad_label_is_rejected_and_named() {
	let err = egress_error(&egress_file(
		"      - host: \"-bad.example.com\"\n        ports: [443]\n",
	));
	assert!(err.contains("-bad.example.com"), "{err}");
	assert!(err.contains("not accepted"), "{err}");
}

#[test]
fn egress_host_with_numeric_last_label_is_rejected() {
	let err = egress_error(&egress_file("      - host: 1.2.3\n        ports: [443]\n"));
	assert!(err.contains("numeric"), "{err}");
}

#[test]
fn egress_wildcard_in_tcp_is_rejected() {
	let err = egress_error(&egress_file("      - tcp: \"*.example.com:443\"\n"));
	assert!(err.contains("not a wildcard"), "{err}");
}

#[test]
fn egress_wildcard_without_a_name_is_rejected() {
	let err = egress_error(&egress_file(
		"      - host: \"*.10.0.0.1\"\n        ports: [443]\n",
	));
	assert!(err.contains("wildcard needs a host name"), "{err}");
}

#[test]
fn egress_with_network_mode_is_rejected() {
	let err = egress_error(
		"services:\n  app:\n    image: x\n    network_mode: none\n    x-podup-egress:\n      - host: a.example.com\n        ports: [443]\n",
	);
	assert!(err.contains("network_mode"), "{err}");
	assert!(err.contains("service 'app'"), "{err}");
}

#[test]
fn egress_without_networks_is_rejected() {
	let err = egress_error(
		"services:\n  app:\n    image: x\n    x-podup-egress:\n      - host: a.example.com\n        ports: [443]\n",
	);
	assert!(err.contains("internal: true"), "{err}");
}

#[test]
fn egress_on_a_network_that_is_not_internal_is_rejected() {
	let err = egress_error(
		"services:\n  app:\n    image: x\n    networks: [open]\n    x-podup-egress:\n      - host: a.example.com\n        ports: [443]\nnetworks:\n  open:\n",
	);
	assert!(
		err.contains("'open' is not declared 'internal: true'"),
		"{err}"
	);
}

#[test]
fn egress_reserved_network_egress_out_is_rejected() {
	let yaml = format!(
		"{}  egress-out-app:\n    internal: true\n",
		egress_file("      - host: a.example.com\n        ports: [443]\n")
	);
	let err = egress_error(&yaml);
	assert!(err.contains("'egress-out-app' is reserved"), "{err}");
}

#[test]
fn egress_reserved_network_for_the_service_is_rejected() {
	let yaml = format!(
		"{}  egress-in-app:\n    internal: true\n",
		egress_file("      - host: a.example.com\n        ports: [443]\n")
	);
	let err = egress_error(&yaml);
	assert!(err.contains("'egress-in-app' is reserved"), "{err}");
}

#[test]
fn egress_service_named_like_its_proxy_is_rejected() {
	let yaml = "services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - host: a.example.com\n        ports: [443]\n  app-egress:\n    image: y\nnetworks:\n  inside:\n    internal: true\n";
	let err = egress_error(yaml);
	assert!(err.contains("'app-egress' is reserved"), "{err}");
}

#[test]
fn egress_job_named_like_its_proxy_is_rejected() {
	let yaml = "services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - host: a.example.com\n        ports: [443]\njobs:\n  app-egress:\n    image: y\n    triggers: {manual: true}\nnetworks:\n  inside:\n    internal: true\n";
	let err = egress_error(yaml);
	assert!(err.contains("'app-egress' is reserved"), "{err}");
}

fn egress_in_pod_mode(pod_value: &str) -> String {
	format!(
		"{}x-podman-pod: {pod_value}\n",
		egress_file("      - host: a.example.com\n        ports: [443]\n")
	)
}

#[test]
fn egress_in_pod_mode_is_rejected() {
	let err = egress_error(&egress_in_pod_mode("true"));
	assert!(err.contains("service 'app'"), "{err}");
	assert!(err.contains("pod mode"), "{err}");
}

#[test]
fn egress_with_pod_mode_false_passes() {
	validate_str(&egress_in_pod_mode("false")).unwrap();
}

#[test]
fn egress_with_non_boolean_pod_mode_is_rejected() {
	let err = egress_error(&egress_in_pod_mode("\"maybe\""));
	assert!(err.contains("x-podman-pod must be a boolean"), "{err}");
}

// x-podup-egress: edge cases of the accepted forms.

#[test]
fn egress_edge_cases_that_pass() {
	let label = "a".repeat(63);
	let last = "b".repeat(61);
	let name_253 = format!("{label}.{label}.{label}.{last}");
	assert_eq!(name_253.len(), 253);
	let cases = [
		("host without ports", egress_file("      - host: a.example.com\n")),
		(
			"empty list",
			"services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-egress: []\nnetworks:\n  inside:\n    internal: true\n".to_string(),
		),
		(
			"port 65535",
			egress_file("      - host: a.example.com\n        ports: [65535]\n"),
		),
		(
			"bracketed IPv6 tcp",
			egress_file("      - tcp: \"[2001:db8::1]:443\"\n"),
		),
		(
			"bare IPv6 host with ports",
			egress_file("      - host: \"2001:db8::1\"\n        ports: [443]\n"),
		),
		(
			"253-byte name",
			egress_file(&format!("      - host: {name_253}\n")),
		),
	];
	for (what, yaml) in cases {
		validate_str(&yaml).unwrap_or_else(|e| panic!("{what}: {e}"));
	}
}

#[test]
fn egress_edge_cases_that_are_rejected_name_the_offending_value() {
	let label = "a".repeat(63);
	let name_254 = format!("{label}.{label}.{label}.{}", "b".repeat(62));
	assert_eq!(name_254.len(), 254);
	let long_label = format!("{}.example.com", "a".repeat(64));
	let cases: Vec<(&str, String, &str)> = vec![
		("empty port", egress_file("      - tcp: \"a.example.com:\"\n"), "a.example.com:"),
		("port 65536", egress_file("      - tcp: \"a.example.com:65536\"\n"), "65536"),
		("signed port", egress_file("      - tcp: \"a.example.com:+443\"\n"), "+443"),
		(
			"unbracketed IPv6 tcp",
			egress_file("      - tcp: \"2001:db8::1:443\"\n"),
			"2001:db8::1:443",
		),
		(
			"bracket without colon",
			egress_file("      - tcp: \"[2001:db8::1]443\"\n"),
			"[2001:db8::1]443",
		),
		(
			"host with a port",
			egress_file("      - host: \"a.example.com:443\"\n        ports: [443]\n"),
			"a.example.com:443",
		),
		(
			"254-byte name",
			egress_file(&format!("      - host: {name_254}\n")),
			name_254.as_str(),
		),
		(
			"64-character label",
			egress_file(&format!("      - host: {long_label}\n")),
			long_label.as_str(),
		),
		(
			"non-ASCII name",
			egress_file("      - host: bücher.example.com\n"),
			"bücher.example.com",
		),
		("empty host", egress_file("      - host: \"\"\n"), "the host is empty"),
		("wildcard only with dot", egress_file("      - host: \"*.\"\n        ports: [443]\n"), "*."),
		("bare wildcard", egress_file("      - host: \"*\"\n        ports: [443]\n"), "*"),
		("wildcard without dot", egress_file("      - host: \"*example.com\"\n        ports: [443]\n"), "*example.com"),
		("address out of range", egress_file("      - host: 10.0.0.256\n        ports: [443]\n"), "10.0.0.256"),
		(
			"bad second entry",
			egress_file(
				"      - host: a.example.com\n        ports: [443]\n      - host: \"-bad.example.com\"\n        ports: [443]\n",
			),
			"x-podup-egress[1]",
		),
		(
			"open second network",
			"services:\n  app:\n    image: x\n    networks: [inside, open]\n    x-podup-egress:\n      - host: a.example.com\n        ports: [443]\nnetworks:\n  inside:\n    internal: true\n  open:\n".to_string(),
			"'open'",
		),
	];
	for (what, yaml, value) in cases {
		let err = egress_error(&yaml);
		assert!(err.contains(value), "{what}: expected {value:?} in: {err}");
	}
}

// x-podup-egress on the init steps: the check runs on what each step really runs,
// with the service's fields inherited.

fn egress_with_step(step: &str) -> String {
	format!(
		"services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - host: a.example.com\n    pre_start:\n{step}networks:\n  inside:\n    internal: true\n  outside: {{}}\n"
	)
}

#[test]
fn init_step_with_network_mode_under_egress_service_is_rejected() {
	let err = egress_error(&egress_with_step(
		"      - image: x\n        network_mode: host\n",
	));
	assert!(err.contains("app/pre_start[1]"), "{err}");
	assert!(err.contains("network_mode"), "{err}");
}

#[test]
fn init_step_adding_a_non_internal_network_is_rejected() {
	let err = egress_error(&egress_with_step(
		"      - image: x\n        networks: [outside]\n",
	));
	assert!(err.contains("app/pre_start[1]"), "{err}");
	assert!(err.contains("'outside'"), "{err}");
	assert!(err.contains("internal: true"), "{err}");
}

#[test]
fn plain_init_step_under_egress_service_passes() {
	validate_str(&egress_with_step("      - command: init\n")).unwrap();
}

#[test]
fn reserved_names_of_an_init_step_come_from_the_owning_service() {
	// The step's label is "app/pre_start[1]"; the reserved twin is "app-egress",
	// so a service with that name collides with the egress proxy of "app".
	let yaml = "services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - host: a.example.com\n    pre_start:\n      - command: init\n  app-egress:\n    image: y\nnetworks:\n  inside:\n    internal: true\n";
	let err = egress_error(yaml);
	assert!(err.contains("reserved"), "{err}");
}

fn egress_tcp_error(tcp: &str) -> String {
	egress_error(&egress_file(&format!("      - tcp: \"{tcp}\"\n")))
}

#[test]
fn malformed_tcp_values_are_refused_at_load_and_name_the_service() {
	for bad in [
		":443",
		"[]:443",
		"a.example.com:443:444",
		"",
		"[example.com]:443",
		"[2001:db8::1]:65536",
	] {
		let err = egress_tcp_error(bad);
		assert!(err.contains("'app'"), "{bad:?}: {err}");
	}
}

#[test]
fn a_bracketed_ipv6_destination_with_a_port_is_accepted() {
	validate_str(&egress_file("      - tcp: \"[2001:db8::1]:443\"\n")).unwrap();
}

#[test]
fn an_explicitly_routed_network_is_refused_for_a_declaring_service() {
	let yaml = "services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - host: a.example.com\n        ports: [443]\nnetworks:\n  inside:\n    internal: false\n";
	let err = egress_error(yaml);
	assert!(
		err.contains("'inside' is not declared 'internal: true'"),
		"{err}"
	);
}

#[test]
fn the_generated_proxy_of_its_own_owner_is_allowed_and_another_owners_mark_is_reserved() {
	let mut file = parse_str(&egress_file(
		"      - host: a.example.com\n        ports: [443]\n",
	))
	.unwrap();
	crate::compose::normalize_default_network(&mut file);
	crate::compose::egress::add_proxies(&mut file).unwrap();
	super::validate(&file).expect("the proxy of the same owner is accepted");

	let wrong = "services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - host: a.example.com\n        ports: [443]\n  app-egress:\n    image: y\n    x-podup-egress-proxy: other\nnetworks:\n  inside:\n    internal: true\n";
	let err = egress_error(wrong);
	assert!(err.contains("reserved"), "{err}");
}

#[test]
fn an_explicitly_non_internal_network_is_refused_for_the_declaring_service() {
	let err = egress_error(
		"services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - host: example.com\nnetworks:\n  inside:\n    internal: false\n",
	);
	assert!(
		err.contains("'inside' is not declared 'internal: true'"),
		"{err}"
	);
}

#[test]
fn split_tcp_splits_on_the_last_colon_and_keeps_brackets() {
	use crate::compose::resolve::egress::split_tcp;
	assert_eq!(
		split_tcp("[2001:db8::1]:443"),
		Some(("[2001:db8::1]", "443"))
	);
	assert_eq!(split_tcp("a.example.com:443:444"), None);
	assert_eq!(split_tcp(":443"), Some(("", "443")));
	assert_eq!(split_tcp(""), None);
}

#[test]
fn tcp_values_without_a_host_or_port_are_refused_at_load() {
	for value in [":443", "[]:443", "a.example.com:443:444", ""] {
		let yaml = format!(
			"services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - tcp: \"{value}\"\nnetworks:\n  inside:\n    internal: true\n"
		);
		assert!(
			validate_str(&yaml).is_err(),
			"tcp {value:?} must be refused"
		);
	}
}
