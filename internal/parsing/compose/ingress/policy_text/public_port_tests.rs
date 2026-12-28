//! The operator's `public-port` lines: a line that names no port is refused
//! where it stands, and podup adds no line of its own after it.

use crate::compose::types::IngressSpec;

/// The declaration of a service that asks for a filter on port 8080.
fn spec() -> IngressSpec {
	IngressSpec {
		policy: "./ingress.policy".to_string(),
		port: 3000,
		publish: "127.0.0.1:8080".to_string(),
		pack: None,
		mem_limit: None,
		cpus: None,
	}
}

/// The error a declaration is refused with, over a project directory holding
/// a policy file of the given text.
fn error(policy: &str) -> String {
	let dir = tempfile::tempdir().expect("tempdir");
	std::fs::write(dir.path().join("ingress.policy"), policy).expect("write the policy");
	super::build("app", &spec(), dir.path())
		.expect_err("the declaration must be refused")
		.to_string()
}

#[test]
fn a_public_port_line_that_names_no_port_is_refused_where_it_stands() {
	let message = error("podup-ingress 1\npublic-host www.example.com\npublic-port http\n");
	assert!(
		message.contains(
			"service 'app' x-podup-ingress: policy: line 3: a public port is a number from 1 to 65535"
		),
		"{message}"
	);
}

/// The effective text of a project holding a policy file of the given text,
/// with the declaration `spec`.
fn text_with(policy: &str, spec: &IngressSpec) -> String {
	let dir = tempfile::tempdir().expect("tempdir");
	std::fs::write(dir.path().join("ingress.policy"), policy).expect("write the policy");
	super::build("app", spec, dir.path()).expect("the declaration is accepted")
}

/// The policy lines `public-port N` for each port of `ports`, in order.
fn public_port_lines(ports: std::ops::RangeInclusive<u16>) -> String {
	ports.map(|port| format!("public-port {port}\n")).collect()
}

#[test]
fn an_ipv6_publish_adds_its_port_as_a_public_port_line() {
	let mut spec = spec();
	spec.publish = "[::1]:8443".to_string();
	let text = text_with("podup-ingress 1\npublic-host www.example.com\n", &spec);
	assert!(text.contains("\npublic-port 8443\n"), "{text}");
}

#[test]
fn a_repeated_public_port_line_is_refused_as_the_filter_refuses_it() {
	// The filter refuses a port written twice; podup refuses it at the same line.
	let policy = format!(
		"podup-ingress 1\npublic-host www.example.com\n{}public-port 9000\n",
		public_port_lines(9000..=9000)
	);
	let message = error(&policy);
	assert!(message.contains("public port given twice"), "{message}");
}

#[test]
fn thirty_two_distinct_public_port_lines_leave_no_room_for_the_publish_port() {
	let policy = format!(
		"podup-ingress 1\npublic-host www.example.com\n{}",
		public_port_lines(9001..=9032)
	);
	let message = error(&policy);
	assert!(message.contains("already holds 32"), "{message}");
}

#[test]
fn thirty_one_public_port_lines_and_the_publish_port_fill_the_filter() {
	let policy = format!(
		"podup-ingress 1\npublic-host www.example.com\n{}",
		public_port_lines(9001..=9031)
	);
	let text = text_with(&policy, &spec());
	assert!(text.contains("\npublic-port 8080\n"), "{text}");
}
