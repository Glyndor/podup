use super::*;
use crate::compose::types::{PortMapping, StringOrU16};

fn short(s: &str) -> PortMapping {
	PortMapping::Short(s.to_string())
}

fn parse_one_short(s: &str) -> Vec<ParsedPort> {
	parse_ports(&[short(s)]).unwrap()
}

// Container port only

#[test]
fn container_port_only() {
	let ports = parse_one_short("80");
	assert_eq!(ports.len(), 1);
	assert_eq!(ports[0].container_port, 80);
	assert_eq!(ports[0].protocol, "tcp");
	assert_eq!(ports[0].host_ip, "");
	assert!(ports[0].host_port.is_none());
}

#[test]
fn container_port_with_explicit_protocol() {
	let ports = parse_one_short("53/udp");
	assert_eq!(ports[0].container_port, 53);
	assert_eq!(ports[0].protocol, "udp");
}

// host:container

#[test]
fn host_colon_container() {
	let ports = parse_one_short("8080:80");
	assert_eq!(ports[0].container_port, 80);
	assert_eq!(ports[0].host_port, Some(8080));
	assert_eq!(ports[0].host_ip, "");
}

// ip:host:container

#[test]
fn ip_host_container() {
	let ports = parse_one_short("127.0.0.1:8080:80");
	assert_eq!(ports[0].container_port, 80);
	assert_eq!(ports[0].host_port, Some(8080));
	assert_eq!(ports[0].host_ip, "127.0.0.1");
}

#[test]
fn ipv6_bracketed() {
	let ports = parse_one_short("[::1]:8080:80");
	assert_eq!(ports[0].container_port, 80);
	assert_eq!(ports[0].host_port, Some(8080));
	assert_eq!(ports[0].host_ip, "::1");
}

#[test]
fn ipv6_bracketed_container_only_has_no_host_port() {
	// `[ip]:container` (no published host port) binds the IPv6 address and
	// lets Podman assign the host port, the no-host-port arm of parse_with_ip.
	let ports = parse_one_short("[::1]:80");
	assert_eq!(ports.len(), 1);
	assert_eq!(ports[0].container_port, 80);
	assert_eq!(ports[0].host_ip, "::1");
	assert!(ports[0].host_port.is_none());
}

#[test]
fn malformed_three_part_short_is_error() {
	// More than one colon but a missing third segment is rejected rather than
	// silently mis-parsed.
	assert!(parse_ports(&[short("1.2.3.4:8080:")]).is_err());
}

// Range expansion

#[test]
fn container_port_range() {
	let ports = parse_one_short("80-82");
	assert_eq!(ports.len(), 3);
	assert_eq!(ports[0].container_port, 80);
	assert_eq!(ports[2].container_port, 82);
}

#[test]
fn host_range_to_container_range() {
	let ports = parse_one_short("8080-8082:80-82");
	assert_eq!(ports.len(), 3);
	assert_eq!(ports[0].host_port, Some(8080));
	assert_eq!(ports[0].container_port, 80);
	assert_eq!(ports[2].host_port, Some(8082));
	assert_eq!(ports[2].container_port, 82);
}

#[test]
fn single_host_expanded_for_container_range() {
	let ports = parse_one_short("8080:80-82");
	assert_eq!(ports.len(), 3);
	assert_eq!(ports[0].host_port, Some(8080));
	assert_eq!(ports[1].host_port, Some(8081));
	assert_eq!(ports[2].host_port, Some(8082));
}

#[test]
fn a_host_range_on_one_container_port_marks_each_entry_with_the_range() {
	let ports = parse_one_short("8000-8002:80");
	assert_eq!(ports.len(), 3);
	for port in &ports {
		assert_eq!(port.host_range, Some((8000, 8002)));
		assert_eq!(port.container_port, 80);
	}
	// The mark is not part of the serialised form, so the pod hash does not move.
	let value = serde_json::to_value(&ports[0]).unwrap();
	assert!(value.get("host_range").is_none(), "{value}");
}

#[test]
fn a_host_range_paired_with_a_container_range_has_no_mark() {
	// Ranges of the same length stay one to one; no host port is chosen for them.
	let ports = parse_one_short("8080-8082:80-82");
	assert!(ports.iter().all(|p| p.host_range.is_none()));
}

#[test]
fn a_single_host_port_has_no_mark() {
	let spread = parse_one_short("8080:80-82");
	assert!(spread.iter().all(|p| p.host_range.is_none()));
	let single = parse_one_short("8080:80");
	assert!(single.iter().all(|p| p.host_range.is_none()));
}

#[test]
fn a_long_form_published_range_is_marked_too() {
	let mapping = PortMapping::Long {
		target: 80,
		published: Some(StringOrU16::String("8000-8002".to_string())),
		protocol: None,
		host_ip: None,
		mode: None,
		app_protocol: None,
		name: None,
	};
	let ports = parse_ports(&[mapping]).unwrap();
	assert_eq!(ports.len(), 3);
	assert!(ports.iter().all(|p| p.host_range == Some((8000, 8002))));
}

// Error cases

#[test]
fn range_start_greater_than_end_is_error() {
	assert!(parse_ports(&[short("85-80")]).is_err());
}

#[test]
fn range_too_large_is_error() {
	let big = format!("1-{}", MAX_PORT_RANGE + 1);
	assert!(parse_ports(&[short(&big)]).is_err());
}

#[test]
fn a_zero_bound_of_a_range_is_refused() {
	// `0` in a range is runtime-assigned, so `127.0.0.1:0-0:8080` would publish a
	// random port: the range is refused instead.
	for text in ["0-0:8080", "0-80:8080", "127.0.0.1:0-0:8080"] {
		assert!(parse_ports(&[short(text)]).is_err(), "{text}");
	}
}

#[test]
fn a_zero_bound_refusal_names_the_entry_and_the_fix() {
	let error = parse_ports(&[short("0-5:80")]).expect_err("0-5 must be refused");
	let text = error.to_string();
	assert!(text.contains("0-5"), "{text}");
	assert!(text.contains("leave the host port out"), "{text}");
}

#[test]
fn a_long_form_zero_bound_is_refused() {
	let mapping = PortMapping::Long {
		target: 80,
		published: Some(StringOrU16::String("0-0".to_string())),
		protocol: None,
		host_ip: None,
		mode: None,
		app_protocol: None,
		name: None,
	};
	let error = parse_ports(&[mapping]).expect_err("long-form 0-0 must be refused");
	assert!(
		error.to_string().contains("leave the host port out"),
		"{error}"
	);
}

#[test]
fn a_single_host_port_range_of_one_is_accepted() {
	let ports = parse_one_short("8000-8000:80");
	assert_eq!(ports.len(), 1);
	assert_eq!(ports[0].host_port, Some(8000));
}

#[test]
fn a_single_zero_host_port_is_still_accepted() {
	// The plain `0:80` and an entry without a host port keep what they did.
	assert!(parse_ports(&[short("0:80")]).is_ok());
	assert!(parse_ports(&[short("80")]).is_ok());
}

#[test]
fn the_total_of_expanded_ports_is_capped() {
	// 100 entries of 1024 ports each is 102 400 mappings, past the cap; ten
	// thousand of them used to expand to ten million before anything checked.
	let many: Vec<_> = (0..10_000).map(|_| short("1-1024")).collect();
	let error = parse_ports(&many).expect_err("ten million mappings must be refused");
	assert!(
		error.to_string().contains("too many published ports"),
		"{error}"
	);
}

#[test]
fn a_service_under_the_cap_still_expands_every_range() {
	let some: Vec<_> = (0..8).map(|_| short("1-1024")).collect();
	assert_eq!(parse_ports(&some).unwrap().len(), 8 * 1024);
}

#[test]
fn invalid_port_string_is_error() {
	assert!(parse_ports(&[short("abc")]).is_err());
}

#[test]
fn invalid_protocol_suffix_is_rejected() {
	// A protocol outside tcp/udp/sctp is a config error, not something to pass
	// verbatim to podman.
	let err = parse_ports(&[short("80/banana")]).unwrap_err();
	assert!(err.to_string().contains("banana"), "got: {err}");
	assert!(parse_ports(&[short("53/udp")]).is_ok());
	assert!(parse_ports(&[short("9/sctp")]).is_ok());
}

#[test]
fn out_of_range_short_port_reports_range() {
	// 99999 overflows the 1-65535 port space; surface a clear range error
	// rather than a generic parse failure.
	let err = parse_ports(&[short("99999:80")]).unwrap_err();
	assert!(err.to_string().contains("out of range"), "got: {err}");
}

#[test]
fn out_of_range_long_published_reports_range() {
	// The numeric long form deserializes (u32) and is range-checked here, so the
	// user sees the same clear message as the short form instead of a serde
	// untagged-enum error.
	let mapping = PortMapping::Long {
		target: 80,
		published: Some(StringOrU16::Number(99999)),
		protocol: None,
		host_ip: None,
		mode: None,
		app_protocol: None,
		name: None,
	};
	let err = parse_ports(&[mapping]).unwrap_err();
	assert!(err.to_string().contains("out of range"), "got: {err}");
}

#[test]
fn long_form_invalid_protocol_is_rejected() {
	let mapping = PortMapping::Long {
		target: 80,
		published: Some(StringOrU16::Number(8080)),
		protocol: Some("banana".to_string()),
		host_ip: None,
		mode: None,
		app_protocol: None,
		name: None,
	};
	assert!(parse_ports(&[mapping]).is_err());
}

#[test]
fn unclosed_ipv6_bracket_is_error() {
	assert!(parse_ports(&[short("[::1:80")]).is_err());
}

#[test]
fn mismatched_host_and_container_ranges_is_error() {
	// A two-port host range cannot map onto a three-port container range.
	let err = parse_ports(&[short("8080-8081:80-82")]).unwrap_err();
	assert!(err.to_string().contains("mismatch"));
}

#[test]
fn ip_with_mismatched_ranges_is_error() {
	let err = parse_ports(&[short("127.0.0.1:8080-8081:80-82")]).unwrap_err();
	assert!(err.to_string().contains("mismatch"));
}

#[test]
fn single_host_port_range_overflow_is_error() {
	// Expanding a single host port across a container range that would carry
	// it past u16::MAX is rejected rather than wrapping.
	let err = parse_ports(&[short("65535:80-81")]).unwrap_err();
	assert!(err.to_string().contains("overflow"));
}

// Long form

#[test]
fn long_form_with_published() {
	let mapping = PortMapping::Long {
		target: 80,
		published: Some(StringOrU16::Number(8080)),
		protocol: Some("tcp".to_string()),
		host_ip: Some("0.0.0.0".to_string()),
		mode: None,
		app_protocol: None,
		name: None,
	};
	let ports = parse_ports(&[mapping]).unwrap();
	assert_eq!(ports[0].container_port, 80);
	assert_eq!(ports[0].host_port, Some(8080));
	assert_eq!(ports[0].host_ip, "0.0.0.0");
}

#[test]
fn long_form_no_published_defaults_to_none() {
	let mapping = PortMapping::Long {
		target: 80,
		published: None,
		protocol: None,
		host_ip: None,
		mode: None,
		app_protocol: None,
		name: None,
	};
	let ports = parse_ports(&[mapping]).unwrap();
	assert!(ports[0].host_port.is_none());
	assert_eq!(ports[0].protocol, "tcp");
}

// to_libpod

#[test]
fn to_libpod_produces_port_mapping() {
	let ports = parse_one_short("8080:80");
	let mappings = to_libpod(&ports);
	assert_eq!(mappings.len(), 1);
	assert_eq!(mappings[0].container_port, 80);
	assert_eq!(mappings[0].host_port, Some(8080));
	assert_eq!(mappings[0].protocol, "tcp");
}

#[test]
fn to_libpod_port_zero_passes_through() {
	let ports = vec![ParsedPort {
		container_port: 80,
		protocol: "tcp".to_string(),
		host_ip: String::new(),
		host_port: Some(0),
		host_range: None,
	}];
	let mappings = to_libpod(&ports);
	assert_eq!(mappings[0].host_port, Some(0));
}

#[test]
fn to_libpod_no_host_port_is_none() {
	let ports = parse_one_short("80");
	let mappings = to_libpod(&ports);
	assert_eq!(mappings[0].host_port, None);
}
