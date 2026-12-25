//! Rules version 2: the `fixed` directive, and the refusal of versions the
//! parser does not know.

use super::*;
use std::net::IpAddr;

fn v2(body: &str) -> Result<Rules, RulesError> {
	Rules::parse(&format!("podup-egress 2\nlisten 3128\n{body}"))
}

#[test]
fn fixed_line_is_read_under_version_two_with_its_name_and_addresses() {
	let rules = v2("fixed 443 api.example.com 443 203.0.113.7 2001:4860:4860::8888\n")
		.expect("the rules parse");
	let fixed = rules.fixed_forwards();
	assert_eq!(fixed.len(), 1);
	assert_eq!(fixed[0].listen, 443);
	assert_eq!(fixed[0].name, "api.example.com");
	assert_eq!(fixed[0].port, 443);
	assert_eq!(
		fixed[0].addresses,
		vec![
			"203.0.113.7".parse::<IpAddr>().unwrap(),
			"2001:4860:4860::8888".parse::<IpAddr>().unwrap()
		]
	);
	assert!(rules.forwards().is_empty(), "a fixed line is not a forward");
}

#[test]
fn version_one_refuses_the_fixed_directive() {
	let err = Rules::parse("podup-egress 1\nlisten 3128\nfixed 443 a.example 443 203.0.113.7\n")
		.expect_err("version 1 has no fixed directive");
	assert!(err.reason.contains("version 2"), "{err}");
}

#[test]
fn an_unknown_version_is_refused() {
	let err = Rules::parse("podup-egress 3\nlisten 3128\n").expect_err("no version 3");
	assert_eq!(err.line, 1);
}

#[test]
fn a_fixed_address_that_is_private_is_refused() {
	for address in ["10.0.0.5", "127.0.0.1", "169.254.1.1", "::1"] {
		let text = format!("fixed 443 a.example 443 {address}\n");
		assert!(v2(&text).is_err(), "{address} must be refused");
	}
}

#[test]
fn a_fixed_line_takes_addresses_and_not_a_name_in_their_place() {
	assert!(v2("fixed 443 a.example 443 other.example\n").is_err());
}

#[test]
fn a_fixed_line_needs_at_least_one_address() {
	assert!(v2("fixed 443 a.example 443\n").is_err());
}

#[test]
fn a_fixed_listener_cannot_share_a_port_with_a_forward_or_the_proxy() {
	assert!(v2("forward 443 203.0.113.9 443\nfixed 443 a.example 443 203.0.113.7\n").is_err());
	assert!(v2("fixed 3128 a.example 443 203.0.113.7\n").is_err());
}

#[test]
fn one_public_and_one_private_address_refuse_the_whole_file() {
	assert!(v2("fixed 443 a.example 443 203.0.113.7 10.0.0.5\n").is_err());
	assert!(v2("fixed 443 a.example 443 10.0.0.5 203.0.113.7\n").is_err());
}

#[test]
fn sixteen_addresses_are_kept_and_seventeen_are_refused() {
	let sixteen: Vec<String> = (1..=16).map(|i| format!("203.0.113.{i}")).collect();
	let rules =
		v2(&format!("fixed 443 a.example 443 {}\n", sixteen.join(" "))).expect("sixteen parse");
	assert_eq!(rules.fixed_forwards()[0].addresses.len(), 16);
	let seventeen: Vec<String> = (1..=17).map(|i| format!("203.0.113.{i}")).collect();
	let err = v2(&format!(
		"fixed 443 a.example 443 {}\n",
		seventeen.join(" ")
	))
	.expect_err("seventeen are refused");
	assert_eq!(err.reason, "fixed takes at most 16 addresses");
}

#[test]
fn a_wildcard_or_an_address_in_the_name_slot_is_refused() {
	let wildcard = v2("fixed 443 *.example.com 443 203.0.113.7\n").expect_err("wildcard refused");
	assert_eq!(wildcard.reason, "fixed takes a host name, then addresses");
	let address = v2("fixed 443 203.0.113.7 443 198.51.100.1\n").expect_err("address name refused");
	assert_eq!(address.reason, "fixed takes a host name, then addresses");
}

#[test]
fn two_fixed_lines_on_one_listen_port_are_refused() {
	let err = v2("fixed 443 a.example 443 203.0.113.7\nfixed 443 b.example 443 198.51.100.1\n")
		.expect_err("the second listener is taken");
	assert_eq!(err.reason, TAKEN_REASON);
	assert_eq!(err.line, 4);
}

#[test]
fn the_name_is_lowercased_and_loses_its_trailing_dot() {
	let rules = v2("fixed 443 API.Example.com. 8443 93.184.216.34\n").expect("parses");
	let fixed = &rules.fixed_forwards()[0];
	assert_eq!(fixed.name, "api.example.com");
	assert_eq!(fixed.port, 8443);
	assert_eq!(
		fixed.addresses,
		vec!["93.184.216.34".parse::<IpAddr>().unwrap()]
	);
}

#[test]
fn an_address_token_that_is_a_name_is_refused() {
	assert!(v2("fixed 443 a.example 443 example.com\n").is_err());
}
