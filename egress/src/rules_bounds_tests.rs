use super::*;

/// Build a rules file with the header and a listen line, followed by `body`.
fn rules(body: &str) -> Rules {
	Rules::parse(&format!("podup-egress 1\nlisten 3128\n{body}")).expect("the rules parse")
}

/// Parse a text that must be refused.
fn refuse(text: &str) -> RulesError {
	Rules::parse(text).expect_err("the rules must be refused")
}

/// A host name, as `normalise_host` returns it.
fn name(s: &str) -> Host {
	Host::Name(s.to_string())
}

/// An IPv4 host.
fn v4(s: &str) -> Host {
	Host::Address(IpAddr::V4(s.parse::<Ipv4Addr>().expect("an IPv4 address")))
}

/// The error with this line number and reason.
fn refusal(line: usize, reason: &'static str) -> RulesError {
	RulesError { line, reason }
}

/// A file-level error prints its reason alone, and a line error prints its line.
#[test]
fn an_error_without_a_line_prints_only_its_reason() {
	assert_eq!(
		Rules::parse("").unwrap_err().to_string(),
		"the first line must be: podup-egress 1, podup-egress 2 or podup-egress 3"
	);
	assert_eq!(
		refuse("podup-egress 1\nlisten 0\n").to_string(),
		"line 2: a port must be a number from 1 to 65535"
	);
}

/// A label of exactly 63 bytes is accepted.
#[test]
fn a_label_of_63_bytes_is_accepted() {
	let text = format!("{}.example", "a".repeat(63));
	assert_eq!(normalise_host(&text), Ok(name(&text)));
}

/// A name of exactly 253 bytes is accepted.
#[test]
fn a_name_of_253_bytes_is_accepted() {
	let label = "a".repeat(50);
	let text = format!("{label}.{label}.{label}.{label}.{}", "a".repeat(49));
	assert_eq!(text.len(), 253);
	assert_eq!(normalise_host(&text), Ok(name(&text)));
}

/// A host with a port attached is refused as an address, and an allow line with one is refused on its line.
#[test]
fn a_host_with_a_port_is_refused() {
	assert_eq!(
		normalise_host("example.org:443"),
		Err(HostError::BadAddress)
	);
	assert_eq!(
		refuse("podup-egress 1\nlisten 3128\nallow example.org:443 443\n"),
		refusal(3, HOST_REASON)
	);
}

/// Brackets and colons are checked as an IPv6 address: a missing bracket, a missing start or a bracketed IPv4 address are refused.
#[test]
fn broken_bracketed_addresses_are_refused() {
	assert_eq!(normalise_host("[2001:db8::1"), Err(HostError::BadLabel));
	assert_eq!(normalise_host("2001:db8::1]"), Err(HostError::BadAddress));
	assert_eq!(normalise_host("[203.0.113.7]"), Err(HostError::BadAddress));
}

/// The largest port and the largest and smallest idle timeouts are accepted.
#[test]
fn the_upper_bounds_are_accepted() {
	assert_eq!(
		Rules::parse("podup-egress 1\nlisten 65535\n")
			.expect("the rules parse")
			.listen(),
		65535
	);
	assert_eq!(rules("idle 86400\n").idle_secs(), 86400);
	assert_eq!(rules("idle 1\n").idle_secs(), 1);
}

/// Numbers too large for their type, or with a sign, are refused on their line.
#[test]
fn numbers_that_do_not_fit_are_refused() {
	assert_eq!(
		refuse("podup-egress 1\nlisten 3128\nidle 18446744073709551616\n"),
		refusal(3, "idle must be a number of seconds from 1 to 86400")
	);
	assert_eq!(
		refuse("podup-egress 1\nlisten 3128\nidle 99999999999999999999\n"),
		refusal(3, "idle must be a number of seconds from 1 to 86400")
	);
	assert_eq!(
		refuse("podup-egress 1\nlisten +3128\n"),
		refusal(2, PORT_REASON)
	);
	assert_eq!(
		refuse("podup-egress 1\nlisten 3128\nallow example.org +443\n"),
		refusal(3, PORT_REASON)
	);
}

/// A directive with too few or too many words is refused on its line.
#[test]
fn a_wrong_word_count_is_refused() {
	assert_eq!(
		refuse("podup-egress 1\nlisten\n"),
		refusal(2, "wrong number of words")
	);
	assert_eq!(
		refuse("podup-egress 1\nlisten 3128 3129\n"),
		refusal(2, "wrong number of words")
	);
	assert_eq!(
		refuse("podup-egress 1\nlisten 3128\nidle 60 extra\n"),
		refusal(3, "wrong number of words")
	);
	assert_eq!(
		refuse("podup-egress 1\nlisten 3128\nforward 587 smtp.example.net\n"),
		refusal(3, "wrong number of words")
	);
	assert_eq!(
		refuse("podup-egress 1\nlisten 3128\nforward 587 smtp.example.net 587 extra\n"),
		refusal(3, "private on a forward needs the rules version 3")
	);
}

/// A header line with a third word is refused as the first line.
#[test]
fn a_header_with_a_third_word_is_refused() {
	assert_eq!(
		refuse("podup-egress 1 extra\nlisten 3128\n"),
		refusal(1, HEADER_REASON)
	);
}

/// A forward with a bad host or a port of 0 is refused on its line.
#[test]
fn a_bad_forward_is_refused() {
	assert_eq!(
		refuse("podup-egress 1\nlisten 3128\nforward 587 exa$mple.net 587\n"),
		refusal(3, HOST_REASON)
	);
	assert_eq!(
		refuse("podup-egress 1\nlisten 3128\nforward 587 smtp.example.net 0\n"),
		refusal(3, PORT_REASON)
	);
	assert_eq!(
		refuse("podup-egress 1\nlisten 3128\nforward 0 smtp.example.net 25\n"),
		refusal(3, PORT_REASON)
	);
}

/// Forwards are kept in file order, and an IPv4 address host is kept as an address.
#[test]
fn forwards_are_kept_in_file_order() {
	let two = rules("forward 587 a.example 25\nforward 588 b.example 26\n");
	assert_eq!(
		two.forwards().to_vec(),
		vec![
			Forward {
				listen: 587,
				host: name("a.example"),
				port: 25,
				private: false,
			},
			Forward {
				listen: 588,
				host: name("b.example"),
				port: 26,
				private: false,
			},
		]
	);
	let address = rules("forward 587 203.0.113.7 587\n");
	assert_eq!(address.forwards()[0].host, v4("203.0.113.7"));
}

/// Old-notation addresses in an allow line are refused, since they read as numbers.
#[test]
fn old_notation_addresses_are_refused() {
	assert_eq!(
		refuse("podup-egress 1\nlisten 3128\nallow 2130706433 443\n"),
		refusal(3, HOST_REASON)
	);
	assert_eq!(
		refuse("podup-egress 1\nlisten 3128\nallow 127.1 443\n"),
		refusal(3, HOST_REASON)
	);
}

/// An IPv6 address in an allow line matches only that address, bracketed or not, and an IPv4-mapped one matches its IPv4 form.
#[test]
fn ipv6_allow_lines_match_their_address() {
	let plain = rules("allow 2001:db8::1 443\n");
	let v6: Host = Host::Address("2001:db8::1".parse().expect("an IPv6 address"));
	assert_eq!(plain.permits(&v6, 443), Some(Permit { private: false }));
	assert_eq!(plain.permits(&v4("203.0.113.1"), 443), None);

	let bracketed = rules("allow [2001:db8::1] 443\n");
	assert_eq!(bracketed.permits(&v6, 443), Some(Permit { private: false }));

	let mapped = rules("allow ::ffff:203.0.113.7 443\n");
	assert_eq!(
		mapped.permits(&v4("203.0.113.7"), 443),
		Some(Permit { private: false })
	);
}

/// A wildcard with `private` covers subdomains only, and marks them private.
#[test]
fn a_private_wildcard_covers_subdomains_only() {
	let wild = rules("allow *.example 5432 private\n");
	assert_eq!(
		wild.permits(&name("db.example"), 5432),
		Some(Permit { private: true })
	);
	assert_eq!(wild.permits(&name("example"), 5432), None);
}

/// A `private` mark on any matching rule makes the permit private, whatever the order of the rules.
#[test]
fn private_does_not_depend_on_rule_order() {
	let marked_first = rules("allow db.example 5432 private\nallow db.example 5432\n");
	assert_eq!(
		marked_first.permits(&name("db.example"), 5432),
		Some(Permit { private: true })
	);
	let marked_last = rules("allow db.example 5432\nallow db.example 5432 private\n");
	assert_eq!(
		marked_last.permits(&name("db.example"), 5432),
		Some(Permit { private: true })
	);
}

/// The line ceiling counts only lines with words, and a refused line is named by its physical number.
#[test]
fn the_line_ceiling_counts_lines_with_words() {
	let mut text = String::new();
	for i in 0..1023 {
		if i % 2 == 0 {
			text.push_str("# note\n");
		} else {
			text.push('\n');
		}
	}
	text.push_str("podup-egress 1\nlisten 3128\n");
	for _ in 0..1022 {
		text.push_str("allow a.example 443\n");
	}
	assert!(Rules::parse(&text).is_ok());

	text.push_str("allow a.example 443\n");
	assert_eq!(refuse(&text), refusal(2048, "too many lines"));
}

/// Bracket and colon forms that are not addresses are refused, and a bracketed address with a port is not a host.
#[test]
fn malformed_address_forms_are_refused() {
	for text in ["fe80::1%eth0", "[]", "[2001:db8::1]]", "2001:db8::1."] {
		assert_eq!(normalise_host(text), Err(HostError::BadAddress), "{text}");
	}
	assert!(normalise_host("[2001:db8::1]:443").is_err());
}

/// Old notations of a number in the last label are refused as numeric labels.
#[test]
fn old_number_notations_in_the_last_label_are_refused() {
	assert_eq!(normalise_host("example.0X1F"), Err(HostError::NumericLabel));
	assert_eq!(normalise_host("010.0.0.1"), Err(HostError::NumericLabel));
}

/// Extra trailing dots are refused, one trailing dot is dropped, and the length limit counts the name without it.
#[test]
fn trailing_dots_and_lengths_are_checked() {
	assert_eq!(normalise_host("a.."), Err(HostError::BadLabel));
	assert_eq!(normalise_host("Example.org.."), Err(HostError::BadLabel));
	assert_eq!(normalise_host("127.0.0.1."), Ok(v4("127.0.0.1")));
	let label = "a".repeat(50);
	let name253 = format!("{label}.{label}.{label}.{label}.{}", "a".repeat(49));
	assert_eq!(normalise_host(&format!("{name253}.")), Ok(name(&name253)));
	let long = format!("{}.{}", "a".repeat(64), "b".repeat(190));
	assert_eq!(normalise_host(&long), Err(HostError::TooLong));
}

/// An IPv4-mapped IPv6 host is read as its IPv4 address, in a host and in an allow line.
#[test]
fn ipv4_mapped_forms_are_read_as_ipv4() {
	assert_eq!(normalise_host("::ffff:203.0.113.7"), Ok(v4("203.0.113.7")));
	let mapped = rules("allow [::ffff:203.0.113.7] 443\n");
	assert_eq!(
		mapped.permits(&v4("203.0.113.7"), 443),
		Some(Permit { private: false })
	);
}

/// A rule's host is normalised like a host: trailing dots dropped, case folded.
#[test]
fn a_rule_host_is_normalised_like_a_host() {
	let exact = rules("allow api.stripe.com. 443\n");
	assert_eq!(
		exact.permits(&name("api.stripe.com"), 443),
		Some(Permit { private: false })
	);
	let wild = rules("allow *.EXAMPLE.ORG 443\n");
	assert_eq!(
		wild.permits(&name("a.example.org"), 443),
		Some(Permit { private: false })
	);
	let forward = rules("forward 587 host.example. 587\nforward 588 API.Example.NET 587\n");
	assert_eq!(forward.forwards()[0].host, name("host.example"));
	assert_eq!(forward.forwards()[1].host, name("api.example.net"));
}

/// The private mark stays on the rule it is written on, for each host and port.
#[test]
fn private_stays_on_its_own_rule() {
	let address = rules("allow 203.0.113.7 443 private\n");
	assert_eq!(
		address.permits(&v4("203.0.113.7"), 443),
		Some(Permit { private: true })
	);
	let db = rules(
		"allow db.example 5432\nallow db.example 443 private\nallow other.example 5432 private\n",
	);
	assert_eq!(
		db.permits(&name("db.example"), 5432),
		Some(Permit { private: false })
	);
	assert_eq!(
		db.permits(&name("db.example"), 443),
		Some(Permit { private: true })
	);
}

/// A file with CRLF line ends parses and permits its rules.
#[test]
fn a_crlf_file_parses() {
	let text = "podup-egress 1\r\nlisten 3128\r\nallow example.org 443\r\n";
	let parsed = Rules::parse(text).expect("the rules parse");
	assert_eq!(parsed.listen(), 3128);
	assert_eq!(
		parsed.permits(&name("example.org"), 443),
		Some(Permit { private: false })
	);
}

/// Directive words and the private word are case sensitive, and a second header line is an unknown directive.
#[test]
fn words_are_case_sensitive_and_the_header_comes_once() {
	assert_eq!(
		refuse("podup-egress 1\nListen 3128\n"),
		refusal(2, "unknown directive")
	);
	assert_eq!(
		refuse("podup-egress 1\nlisten 3128\nallow example.org 443 PRIVATE\n"),
		refusal(3, "the only word allowed after the port is: private")
	);
	assert_eq!(
		refuse("podup-egress 1\nlisten 3128\npodup-egress 1\n"),
		refusal(3, "unknown directive")
	);
}

/// Directives may come in any order, the ports 1 and 65535 are accepted, and a missing listen line is named.
#[test]
fn order_and_port_bounds_are_accepted() {
	let early = Rules::parse("podup-egress 1\nallow example.org 443\nlisten 3128\n")
		.expect("the rules parse");
	assert_eq!(early.listen(), 3128);
	assert_eq!(
		early.permits(&name("example.org"), 443),
		Some(Permit { private: false })
	);
	assert_eq!(
		Rules::parse("podup-egress 1\nlisten 1\n")
			.expect("the rules parse")
			.listen(),
		1
	);
	assert_eq!(
		rules("allow example.org 65535\n").permits(&name("example.org"), 65535),
		Some(Permit { private: false })
	);
	assert_eq!(
		rules("forward 65535 203.0.113.7 65535\n").forwards()[0],
		Forward {
			listen: 65535,
			host: v4("203.0.113.7"),
			port: 65535,
			private: false,
		}
	);
	assert_eq!(
		refuse("podup-egress 1\nlisten 3128\nforward 587 host.example 18446744073709551616\n"),
		refusal(3, PORT_REASON)
	);
	assert_eq!(
		Rules::parse("podup-egress 1\n").unwrap_err().to_string(),
		"listen is missing"
	);
}

/// A wildcard with two stars is refused, a wildcard does not match a name that only ends in its suffix, and comment lines do not count toward the line ceiling.
#[test]
fn wildcards_and_comment_lines_follow_their_rules() {
	assert_eq!(
		refuse("podup-egress 1\nlisten 3128\nallow *.*.example.org 443\n"),
		refusal(3, WILDCARD_REASON)
	);
	let wild = rules("allow *.example.org 443\n");
	assert_eq!(wild.permits(&name("xexample.org"), 443), None);
	assert_eq!(wild.permits(&name("a.example.org"), 80), None);
	let mut text = "# note\n".repeat(1025);
	text.push_str("podup-egress 1\nlisten 3128\n");
	assert!(Rules::parse(&text).is_ok());
}
