use std::collections::HashMap;
use std::net::IpAddr;

use podup_egress::rules::{normalise_host, Rules};

use crate::compose::types::service::EgressRule;
use crate::error::ComposeError;

use super::rules_file::{rules_file, rules_file_with, LISTEN};

fn host(host: &str, ports: &[u16]) -> EgressRule {
	EgressRule {
		host: Some(host.into()),
		ports: ports.into(),
		tcp: None,
		private: false,
	}
}

fn tcp(tcp: &str) -> EgressRule {
	EgressRule {
		host: None,
		ports: vec![],
		tcp: Some(tcp.into()),
		private: false,
	}
}

fn private_tcp(name: &str) -> EgressRule {
	EgressRule {
		private: true,
		..tcp(name)
	}
}

fn private_host(host: &str, ports: &[u16]) -> EgressRule {
	EgressRule {
		private: true,
		..self::host(host, ports)
	}
}

#[test]
fn writes_supported_rules_in_order_and_with_defaults() {
	let text = rules_file(
		"web",
		&[
			host("example.com", &[]),
			host("*.example.org", &[80, 443]),
			host("192.0.2.1", &[22]),
			host("2001:db8::1", &[8443]),
			host("[2001:db8::2]", &[9443]),
			tcp("[2001:db8::3]:9000"),
		],
	)
	.unwrap();
	assert_eq!(text, "podup-egress 2\nlisten 3128\nallow example.com 443\nallow *.example.org 80\nallow *.example.org 443\nallow 192.0.2.1 22\nallow 2001:db8::1 8443\nallow [2001:db8::2] 9443\nforward 9000 [2001:db8::3] 9000\n");
	assert_eq!(LISTEN, 3128);
}

#[test]
fn empty_list_only_writes_header_and_listener() {
	assert_eq!(
		rules_file("web", &[]).unwrap(),
		"podup-egress 2\nlisten 3128\n"
	);
}

#[test]
fn repeated_entries_are_written_once() {
	let text = rules_file(
		"web",
		&[host("example.com", &[443]), host("example.com", &[443])],
	)
	.unwrap();
	assert_eq!(text.matches("allow example.com 443\n").count(), 1);
	let text = rules_file(
		"web",
		&[tcp("[2001:db8::4]:9000"), tcp("[2001:db8::4]:9000")],
	)
	.unwrap();
	assert_eq!(text.matches("forward 9000 [2001:db8::4] 9000\n").count(), 1);
}

#[test]
fn refuses_forward_port_collisions_with_both_entries_named() {
	let err = rules_file("web", &[tcp("one.example:9000"), tcp("two.example:9000")]).unwrap_err();
	let ComposeError::Unsupported(message) = err else {
		panic!("expected Unsupported")
	};
	assert!(message.contains("tcp entries 1 and 2 collide"));
	assert!(message.contains("only one TCP destination can use a port"));
}

#[test]
fn refuses_listener_port_forward() {
	let err = rules_file("web", &[tcp("one.example:3128")]).unwrap_err();
	let ComposeError::Unsupported(message) = err else {
		panic!("expected Unsupported")
	};
	assert!(message.contains("service 'web'"));
	assert!(message.contains("3128"));
}

#[test]
fn parsed_file_permits_exactly_the_declared_hosts_and_ports() {
	let text = rules_file(
		"web",
		&[
			host("example.com", &[443]),
			host("*.example.org", &[80]),
			host("2001:db8::1", &[8443]),
		],
	)
	.unwrap();
	let parsed = Rules::parse(&text).unwrap();
	let name = |s| normalise_host(s).unwrap();
	assert!(parsed.permits(&name("example.com"), 443).is_some());
	assert!(parsed.permits(&name("a.example.org"), 80).is_some());
	assert!(parsed.permits(&name("2001:db8::1"), 8443).is_some());
	assert!(parsed.permits(&name("example.com"), 80).is_none());
	assert!(parsed.permits(&name("other.example"), 443).is_none());
}

#[test]
fn a_wildcard_with_an_empty_or_dotless_body_is_refused() {
	for bad in ["*.", "*example.com", "*.bad host"] {
		assert!(rules_file("web", &[host(bad, &[443])]).is_err(), "{bad:?}");
	}
}

#[test]
fn a_name_resolved_to_addresses_is_written_as_one_fixed_line() {
	let mut targets = super::rules_file::Targets::new();
	targets.insert(
		("db.example".to_string(), 5432),
		vec![
			"192.0.2.10".parse().unwrap(),
			"2001:db8::10".parse().unwrap(),
		],
	);
	let text =
		super::rules_file::rules_file_with("web", &[tcp("db.example:5432")], &targets).unwrap();
	assert!(
		text.contains("fixed 5432 db.example 5432 192.0.2.10 2001:db8::10\n"),
		"{text}"
	);
}

#[test]
fn tcp_names_are_normalised_deduplicated_and_addresses_are_left_out() {
	let names = super::rules_file::tcp_names(&[
		tcp("DB.example:443"),
		tcp("db.example:443"),
		tcp("db.example:8443"),
		tcp("192.0.2.1:443"),
	]);
	assert_eq!(
		names,
		vec![
			("db.example".to_string(), 443, false),
			("db.example".to_string(), 8443, false)
		]
	);
}

#[test]
fn a_private_tcp_address_is_a_version_three_forward_line_with_the_word() {
	let text = rules_file("web", &[private_tcp("10.0.0.5:5432")]).unwrap();
	assert_eq!(
		text,
		"podup-egress 3\nlisten 3128\nforward 5432 10.0.0.5 5432 private\n"
	);
}

#[test]
fn a_private_host_stays_version_two_with_the_allow_word() {
	let text = rules_file("web", &[private_host("10.0.0.5", &[8443])]).unwrap();
	assert_eq!(
		text,
		"podup-egress 2\nlisten 3128\nallow 10.0.0.5 8443 private\n"
	);
}

#[test]
fn a_private_tcp_name_is_a_version_three_fixed_line_with_the_word() {
	let mut targets = HashMap::new();
	targets.insert(
		("db.example".to_string(), 5432),
		vec!["10.0.0.5".parse::<IpAddr>().unwrap()],
	);
	let text =
		super::rules_file::rules_file_with("web", &[private_tcp("db.example:5432")], &targets)
			.unwrap();
	assert_eq!(
		text,
		"podup-egress 3\nlisten 3128\nfixed 5432 db.example 5432 10.0.0.5 private\n"
	);
}

#[test]
fn a_literal_refused_without_the_mark_says_how_to_allow_it() {
	let err = rules_file("web", &[tcp("10.0.0.5:5432")]).unwrap_err();
	let ComposeError::Unsupported(message) = err else {
		panic!("expected Unsupported")
	};
	assert!(message.contains("address 10.0.0.5 is refused by the proxy (private)"));
	assert!(message.ends_with("; set private: true on this entry to allow it"));
}

#[test]
fn a_loopback_literal_stays_refused_with_the_mark_and_names_no_way_out() {
	let err = rules_file("web", &[private_tcp("127.0.0.1:5432")]).unwrap_err();
	let ComposeError::Unsupported(message) = err else {
		panic!("expected Unsupported")
	};
	assert!(message.contains("address 127.0.0.1 is refused by the proxy (loopback)"));
	assert!(!message.contains("set private: true"));
}

#[test]
fn the_same_destination_marked_on_one_entry_only_is_refused() {
	let err = rules_file(
		"web",
		&[tcp("db.example:5432"), private_tcp("DB.example:5432")],
	)
	.unwrap_err();
	let ComposeError::Unsupported(message) = err else {
		panic!("expected Unsupported")
	};
	assert!(message
		.contains("tcp entries 1 and 2 name the same destination, one of them private; keep one"));
}

#[test]
fn a_tcp_port_zero_is_never_written_into_the_rules() {
	// The load refuses port zero (resolve/egress.rs); the generator writes no line for a name without addresses.
	let text =
		rules_file("web", &[tcp("db.example:0")]).expect("the generator skips an unresolved name");
	assert!(!text.contains(" 0\n"), "{text}");
}

#[test]
fn the_same_destination_in_two_cases_is_one_line_not_a_collision() {
	let targets = HashMap::from([(
		("db.example".to_string(), 9000),
		vec![IpAddr::from([203, 0, 113, 9])],
	)]);
	let rules = [
		tcp("DB.example:9000"),
		tcp("db.example:9000"),
		tcp("db.example.:9000"),
	];
	let text = rules_file_with("web", &rules, &targets).expect("one destination, written once");
	assert_eq!(
		text.matches("fixed 9000 db.example 9000 203.0.113.9")
			.count(),
		1,
		"{text}"
	);
}

#[test]
fn a_wildcard_with_a_space_in_its_body_is_refused() {
	let err = rules_file("web", &[host("*.bad host", &[443])])
		.expect_err("the body is not one host name")
		.to_string();
	assert!(err.contains("is not a host name or address"), "{err}");
}

#[test]
fn a_tcp_entry_without_a_port_is_refused() {
	let err = rules_file("web", &[tcp("db.example")])
		.expect_err("no port")
		.to_string();
	assert!(err.contains("tcp entry must be host:port"), "{err}");
}

#[test]
fn a_tcp_entry_with_a_non_numeric_port_is_refused() {
	let err = rules_file("web", &[tcp("db.example:http")])
		.expect_err("the port is not a number")
		.to_string();
	assert!(err.contains("tcp entry has an invalid port"), "{err}");
}

#[test]
fn a_host_rule_with_port_zero_is_refused_not_written() {
	assert!(rules_file("web", &[host("example.com", &[0])]).is_err());
}

#[test]
fn one_name_on_two_ports_writes_one_fixed_line_per_port() {
	let targets = HashMap::from([
		(
			("db.example".to_string(), 443),
			vec![IpAddr::from([203, 0, 113, 9])],
		),
		(
			("db.example".to_string(), 8443),
			vec![IpAddr::from([203, 0, 113, 9])],
		),
	]);
	let text = rules_file_with(
		"web",
		&[tcp("db.example:443"), tcp("db.example:8443")],
		&targets,
	)
	.expect("two ports, two lines");
	assert!(
		text.contains("fixed 443 db.example 443 203.0.113.9\n"),
		"{text}"
	);
	assert!(
		text.contains("fixed 8443 db.example 8443 203.0.113.9\n"),
		"{text}"
	);
}

#[test]
fn a_private_literal_tcp_address_is_refused_when_the_file_is_read() {
	let err = rules_file("web", &[tcp("10.0.0.5:5432")])
		.expect_err("a rule for a private address could not pass");
	let msg = err.to_string();
	assert!(msg.contains("10.0.0.5"), "{msg}");
	assert!(msg.contains("(private)"), "{msg}");
}

#[test]
fn a_private_literal_host_is_refused_when_the_file_is_read() {
	let err = rules_file("web", &[host("10.0.0.1", &[5432])])
		.expect_err("an allow for a private address could not pass");
	assert!(err.to_string().contains("(private)"), "{err}");
}

#[test]
fn a_loopback_literal_is_refused_with_its_reason() {
	let err = rules_file("web", &[host("127.0.0.1", &[443])])
		.expect_err("the proxy refuses the loopback address");
	assert!(err.to_string().contains("(loopback)"), "{err}");
}

#[test]
fn an_ipv6_loopback_literal_is_refused_with_its_reason() {
	let err = rules_file("web", &[host("::1", &[443])])
		.expect_err("the proxy refuses the IPv6 loopback address");
	assert!(err.to_string().contains("::1"), "{err}");
	assert!(err.to_string().contains("(loopback)"), "{err}");
}

#[test]
fn a_public_literal_address_is_written_as_a_forward_or_an_allow() {
	let text = rules_file(
		"web",
		&[tcp("203.0.113.7:5432"), host("203.0.113.8", &[22])],
	)
	.unwrap();
	assert!(text.contains("forward 5432 203.0.113.7 5432\n"), "{text}");
	assert!(text.contains("allow 203.0.113.8 22\n"), "{text}");
}

#[test]
fn a_private_wildcard_covers_a_name_listed_without_the_mark() {
	let text = rules_file(
		"web",
		&[
			private_host("*.corp.example", &[443]),
			host("db.corp.example", &[443, 5432]),
		],
	)
	.unwrap();
	let lines: Vec<&str> = text.lines().collect();
	assert!(
		lines.contains(&"allow *.corp.example 443 private"),
		"{text}"
	);
	assert!(lines.contains(&"allow db.corp.example 443"), "{text}");
	assert!(lines.contains(&"allow db.corp.example 5432"), "{text}");
	let parsed = Rules::parse(&text).unwrap();
	let name = |s| normalise_host(s).unwrap();
	let on_443 = parsed.permits(&name("db.corp.example"), 443).unwrap();
	assert!(on_443.private, "the wildcard mark must cover db on 443");
	let on_5432 = parsed.permits(&name("db.corp.example"), 5432).unwrap();
	assert!(!on_5432.private, "5432 is listed only without the mark");
}

#[test]
fn the_pinned_proxy_refuses_version_three_and_reads_version_two() {
	let v3 = "podup-egress 3\nlisten 0.0.0.0:1\nforward 5432 10.0.0.5 5432 private\n";
	let err = super::rules_file::proxy_reads("web", v3, 2)
		.unwrap_err()
		.to_string();
	assert!(err.contains("needs a newer egress proxy"), "{err}");
	assert!(super::rules_file::proxy_reads("web", v3, 3).is_ok());
	assert!(super::rules_file::proxy_reads("web", "podup-egress 2\nlisten 0.0.0.0:1\n", 2).is_ok());
}
