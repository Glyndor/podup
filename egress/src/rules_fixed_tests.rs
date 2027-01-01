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
	let err = Rules::parse("podup-egress 4\nlisten 3128\n").expect_err("no version 4");
	assert_eq!(err.line, 1);
}

fn v3(body: &str) -> Result<Rules, RulesError> {
	Rules::parse(&format!("podup-egress 3\nlisten 3128\n{body}"))
}

#[test]
fn version_three_fixed_line_marked_private_takes_both_addresses() {
	let rules =
		v3("fixed 5432 db.internal 5432 10.0.0.5 100.64.0.9 private\n").expect("the rules parse");
	assert_eq!(
		rules.fixed_forwards()[0],
		FixedForward {
			listen: 5432,
			name: "db.internal".to_string(),
			port: 5432,
			addresses: vec![
				"10.0.0.5".parse::<IpAddr>().unwrap(),
				"100.64.0.9".parse::<IpAddr>().unwrap()
			],
			private: true,
		}
	);
}

#[test]
fn version_three_fixed_line_without_the_word_is_not_private() {
	let rules = v3("fixed 5432 db.internal 5432 203.0.113.7\n").expect("the rules parse");
	assert!(!rules.fixed_forwards()[0].private);
}

#[test]
fn version_two_refuses_private_on_a_fixed_line() {
	let err =
		v2("fixed 5432 db.internal 5432 10.0.0.5 private\n").expect_err("version 2 refuses it");
	assert_eq!(err.line, 3);
	assert_eq!(err.reason, "private on a fixed needs the rules version 3");
}

#[test]
fn version_one_refuses_private_on_a_fixed_line_as_it_refuses_any_fixed_line() {
	let err =
		Rules::parse("podup-egress 1\nlisten 3128\nfixed 5432 db.internal 5432 10.0.0.5 private\n")
			.expect_err("version 1 has no fixed directive");
	assert_eq!(err.reason, "fixed needs the rules version 2");
}

#[test]
fn a_version_two_fixed_line_reads_as_before_with_private_false() {
	let rules = v2("fixed 443 api.example.com 443 203.0.113.7 2001:4860:4860::8888\n")
		.expect("the rules parse");
	assert_eq!(
		rules.fixed_forwards()[0],
		FixedForward {
			listen: 443,
			name: "api.example.com".to_string(),
			port: 443,
			addresses: vec![
				"203.0.113.7".parse::<IpAddr>().unwrap(),
				"2001:4860:4860::8888".parse::<IpAddr>().unwrap()
			],
			private: false,
		}
	);
}

#[test]
fn a_private_fixed_line_still_refuses_what_a_private_mark_does_not_lift() {
	let cases = [
		("127.0.0.1", "loopback"),
		("169.254.169.254", "link_local"),
		("169.254.1.1", "link_local"),
		("224.0.0.1", "multicast"),
		("0.0.0.0", "unspecified"),
		("::1", "loopback"),
		("fe80::1", "link_local"),
	];
	for (address, reason) in cases {
		let err = v3(&format!("fixed 5432 db.internal 5432 {address} private\n"))
			.expect_err("the address is refused");
		assert_eq!(err.line, 3, "{address}");
		assert_eq!(err.reason, reason, "{address}");
	}
	let mixed = v3("fixed 5432 db.internal 5432 10.0.0.5 127.0.0.1 private\n")
		.expect_err("one refused address refuses the line");
	assert_eq!(mixed.reason, "loopback");
}

#[test]
fn a_fixed_private_address_without_the_word_is_refused() {
	let err = v3("fixed 5432 db.internal 5432 10.0.0.5\n").expect_err("private needs the word");
	assert_eq!(err.reason, "private");
}

#[test]
fn a_fixed_line_with_only_the_word_after_the_port_is_refused() {
	let err = v3("fixed 5432 db.internal 5432 private\n").expect_err("no address is left");
	assert_eq!(err.reason, "wrong number of words");
}

#[test]
fn the_word_before_an_address_is_refused() {
	let err = v3("fixed 5432 db.internal 5432 private 10.0.0.5\n").expect_err("refused");
	assert_eq!(err.reason, "fixed takes addresses after the port");
}

#[test]
fn sixteen_private_addresses_with_the_word_are_kept_and_seventeen_are_refused() {
	let sixteen: Vec<String> = (1..=16).map(|i| format!("10.0.0.{i}")).collect();
	let rules = v3(&format!(
		"fixed 5432 db.internal 5432 {} private\n",
		sixteen.join(" ")
	))
	.expect("sixteen parse");
	assert_eq!(rules.fixed_forwards()[0].addresses.len(), 16);
	assert!(rules.fixed_forwards()[0].private);
	let seventeen: Vec<String> = (1..=17).map(|i| format!("10.0.0.{i}")).collect();
	let err = v3(&format!(
		"fixed 5432 db.internal 5432 {} private\n",
		seventeen.join(" ")
	))
	.expect_err("seventeen are refused");
	assert_eq!(err.reason, "fixed takes at most 16 addresses");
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

#[test]
fn version_three_forward_marked_private_is_private() {
	let rules = v3("forward 5432 10.0.0.5 5432 private\n").expect("the rules parse");
	assert!(rules.forwards()[0].private);
}

#[test]
fn version_three_forward_without_the_word_is_not_private() {
	let rules = v3("forward 5432 10.0.0.5 5432\n").expect("the rules parse");
	assert!(!rules.forwards()[0].private);
}

#[test]
fn version_two_refuses_private_on_a_forward_line() {
	let err = v2("forward 5432 10.0.0.5 5432 private\n").expect_err("version 2 refuses it");
	assert_eq!(err.line, 3);
	assert_eq!(err.reason, "private on a forward needs the rules version 3");
}

#[test]
fn version_one_refuses_private_on_a_forward_line() {
	let err = Rules::parse("podup-egress 1\nlisten 3128\nforward 5432 10.0.0.5 5432 private\n")
		.expect_err("version 1 refuses it");
	assert_eq!(err.line, 3);
	assert_eq!(err.reason, "private on a forward needs the rules version 3");
}

#[test]
fn a_version_two_forward_line_reads_as_before_with_private_false() {
	let rules = v2("forward 5432 10.0.0.5 5432\n").expect("the rules parse");
	assert_eq!(rules.forwards()[0].port, 5432);
	assert!(!rules.forwards()[0].private);
}

#[test]
fn a_forward_with_another_word_after_the_port_is_refused() {
	let err = v3("forward 5432 10.0.0.5 5432 public\n").expect_err("only private may follow");
	assert_eq!(
		err.reason,
		"the only word allowed after the port is: private"
	);
}

#[test]
fn a_forward_with_more_than_five_words_is_refused() {
	let err = v3("forward 5432 10.0.0.5 5432 private private\n").expect_err("too many words");
	assert_eq!(err.reason, "wrong number of words");
}
