use super::*;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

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

/// The name `API.Stripe.com` is lowercased and keeps its labels.
#[test]
fn a_name_is_lowercased() {
	assert_eq!(normalise_host("API.Stripe.com"), Ok(name("api.stripe.com")));
}

/// One trailing dot is removed before the name is checked.
#[test]
fn a_trailing_dot_is_removed() {
	assert_eq!(
		normalise_host("api.stripe.com."),
		Ok(name("api.stripe.com"))
	);
}

/// Empty text and a lone dot both leave no name.
#[test]
fn an_empty_host_is_refused() {
	assert_eq!(normalise_host(""), Err(HostError::Empty));
	assert_eq!(normalise_host("."), Err(HostError::Empty));
}

/// Empty labels, leading or trailing hyphens, spaces and non-ASCII letters are refused.
#[test]
fn bad_labels_are_refused() {
	assert_eq!(normalise_host("a..b"), Err(HostError::BadLabel));
	assert_eq!(normalise_host("-a.example"), Err(HostError::BadLabel));
	assert_eq!(normalise_host("a-.example"), Err(HostError::BadLabel));
	assert_eq!(normalise_host("exa mple.org"), Err(HostError::BadLabel));
	assert_eq!(normalise_host("bücher.example"), Err(HostError::BadLabel));
}

/// A label of 64 bytes is one byte too long.
#[test]
fn a_label_longer_than_63_bytes_is_refused() {
	let host = format!("{}.example", "a".repeat(64));
	assert_eq!(normalise_host(&host), Err(HostError::BadLabel));
}

/// A name of 254 bytes is one byte over the limit, and the length is checked first.
#[test]
fn a_name_longer_than_253_bytes_is_refused() {
	let host = vec!["a".repeat(50); 5].join(".");
	assert_eq!(host.len(), 254);
	assert_eq!(normalise_host(&host), Err(HostError::TooLong));
}

/// A strict dotted quad is an IPv4 address, not a name.
#[test]
fn a_dotted_quad_is_an_address() {
	assert_eq!(normalise_host("203.0.113.7"), Ok(v4("203.0.113.7")));
}

/// Bracketed and bare IPv6 addresses are accepted.
#[test]
fn ipv6_addresses_are_accepted() {
	let expected = Ok(Host::Address(IpAddr::V6(
		"2001:db8::1".parse::<Ipv6Addr>().expect("an IPv6 address"),
	)));
	assert_eq!(normalise_host("[2001:db8::1]"), expected);
	assert_eq!(normalise_host("2001:db8::1"), expected);
}

/// An IPv4-mapped IPv6 address becomes the IPv4 address it carries.
#[test]
fn an_ipv4_mapped_address_becomes_ipv4() {
	assert_eq!(
		normalise_host("[::ffff:203.0.113.7]"),
		Ok(v4("203.0.113.7"))
	);
}

/// Text that looks like IPv6 but does not parse is refused as an address.
#[test]
fn a_broken_ipv6_address_is_refused() {
	assert_eq!(normalise_host("[2001:db8::zz]"), Err(HostError::BadAddress));
	assert_eq!(normalise_host("1:2"), Err(HostError::BadAddress));
}

/// Numbers and old-style notations in the last label are never accepted as a name.
#[test]
fn a_numeric_last_label_is_refused() {
	assert_eq!(normalise_host("2130706433"), Err(HostError::NumericLabel));
	assert_eq!(normalise_host("0x7f.1"), Err(HostError::NumericLabel));
	assert_eq!(normalise_host("example.0x1f"), Err(HostError::NumericLabel));
	assert_eq!(normalise_host("127.1"), Err(HostError::NumericLabel));
	assert_eq!(
		normalise_host("host.example.123"),
		Err(HostError::NumericLabel)
	);
}

/// Digits in a label that is not the last one are fine.
#[test]
fn digits_before_the_last_label_are_fine() {
	assert_eq!(
		normalise_host("1.2.3.4.example"),
		Ok(name("1.2.3.4.example"))
	);
}

/// An underscore is allowed in a label, as DNS records such as DMARC use it.
#[test]
fn an_underscore_is_allowed_in_a_label() {
	assert_eq!(
		normalise_host("_dmarc.example.org"),
		Ok(name("_dmarc.example.org"))
	);
}

/// The smallest file is valid and gets the default idle time and no forwards.
#[test]
fn the_minimal_file_gets_defaults() {
	let parsed = Rules::parse("podup-egress 1\nlisten 3128\n").expect("the rules parse");
	assert_eq!(parsed.listen(), 3128);
	assert_eq!(parsed.idle_secs(), 300);
	assert!(parsed.forwards().is_empty());
	assert_eq!(parsed.permits(&name("example.org"), 443), None);
}

/// Comments, blank lines, tabs and trailing comments are ignored.
#[test]
fn comments_and_blank_lines_are_ignored() {
	let text = "# top\n\npodup-egress 1   # version\n\tlisten 3128\nidle 60\nallow example.org 443 # trailing\n";
	let parsed = Rules::parse(text).expect("the rules parse");
	assert_eq!(parsed.idle_secs(), 60);
	assert_eq!(
		parsed.permits(&name("example.org"), 443),
		Some(Permit { private: false })
	);
}

/// A forward line is read into the forwards list.
#[test]
fn a_forward_is_read() {
	let parsed = rules("forward 587 smtp.example.net 587\n");
	assert_eq!(
		parsed.forwards().to_vec(),
		vec![Forward {
			listen: 587,
			host: name("smtp.example.net"),
			port: 587,
			private: false,
		}]
	);
}

/// A file with no line of tokens has no header.
#[test]
fn an_empty_file_has_no_header() {
	assert_eq!(refuse(""), refusal(0, HEADER_REASON));
	assert_eq!(
		refuse("# only a comment\n\n   \n"),
		refusal(0, HEADER_REASON)
	);
}

/// The header must say version 1, and it must come first.
#[test]
fn a_wrong_header_is_refused() {
	assert_eq!(refuse("podup-egress 4\n"), refusal(1, HEADER_REASON));
	assert_eq!(refuse("listen 3128\n"), refusal(1, HEADER_REASON));
}

/// Without a listen line the file is refused at the end.
#[test]
fn a_file_without_listen_is_refused() {
	assert_eq!(
		refuse("podup-egress 1\nallow example.org 443\n"),
		refusal(0, "listen is missing")
	);
}

/// A second listen line is refused on its own line.
#[test]
fn a_second_listen_is_refused() {
	assert_eq!(
		refuse("podup-egress 1\nlisten 3128\nlisten 3129\n"),
		refusal(3, "listen is given twice")
	);
}

/// Ports outside 1 to 65535, or not numbers, are refused on their line.
#[test]
fn bad_ports_are_refused() {
	assert_eq!(
		refuse("podup-egress 1\nlisten 0\n"),
		refusal(2, PORT_REASON)
	);
	assert_eq!(
		refuse("podup-egress 1\nlisten 65536\n"),
		refusal(2, PORT_REASON)
	);
	assert_eq!(
		refuse("podup-egress 1\nlisten abc\n"),
		refusal(2, PORT_REASON)
	);
	assert_eq!(
		refuse("podup-egress 1\nlisten 3128\nallow example.org 0\n"),
		refusal(3, PORT_REASON)
	);
}

/// Idle times outside 1 to 86400, or not numbers, are refused; a second idle line too.
#[test]
fn bad_idle_times_are_refused() {
	let reason = "idle must be a number of seconds from 1 to 86400";
	assert_eq!(
		refuse("podup-egress 1\nlisten 3128\nidle 0\n"),
		refusal(3, reason)
	);
	assert_eq!(
		refuse("podup-egress 1\nlisten 3128\nidle 86401\n"),
		refusal(3, reason)
	);
	assert_eq!(
		refuse("podup-egress 1\nlisten 3128\nidle x\n"),
		refusal(3, reason)
	);
	assert_eq!(
		refuse("podup-egress 1\nlisten 3128\nidle 60\nidle 61\n"),
		refusal(4, "idle is given twice")
	);
}

/// An allow line has three or four words, no more.
#[test]
fn allow_with_the_wrong_word_count_is_refused() {
	assert_eq!(
		refuse("podup-egress 1\nlisten 3128\nallow example.org\n"),
		refusal(3, "wrong number of words")
	);
	assert_eq!(
		refuse("podup-egress 1\nlisten 3128\nallow example.org 443 private extra\n"),
		refusal(3, "wrong number of words")
	);
}

/// The only word allowed after the port is `private`.
#[test]
fn a_word_other_than_private_is_refused() {
	assert_eq!(
		refuse("podup-egress 1\nlisten 3128\nallow example.org 443 public\n"),
		refusal(3, "the only word allowed after the port is: private")
	);
}

/// A wildcard needs a name after `*.`; a `*` alone is not a host at all.
#[test]
fn a_bad_wildcard_is_refused() {
	let wildcard = "a wildcard needs a host name after *.";
	assert_eq!(
		refuse("podup-egress 1\nlisten 3128\nallow *.203.0.113.7 443\n"),
		refusal(3, wildcard)
	);
	assert_eq!(
		refuse("podup-egress 1\nlisten 3128\nallow *. 443\n"),
		refusal(3, wildcard)
	);
	assert_eq!(
		refuse("podup-egress 1\nlisten 3128\nallow * 443\n"),
		refusal(3, HOST_REASON)
	);
}

/// A host with a character that is not allowed is refused.
#[test]
fn a_host_with_a_dollar_sign_is_refused() {
	assert_eq!(
		refuse("podup-egress 1\nlisten 3128\nallow exa$mple.org 443\n"),
		refusal(3, HOST_REASON)
	);
}

/// A forward on the listen port is refused, whichever line comes first.
#[test]
fn a_forward_on_the_listen_port_is_refused() {
	assert_eq!(
		refuse("podup-egress 1\nlisten 3128\nforward 3128 smtp.example.net 587\n"),
		refusal(3, TAKEN_REASON)
	);
	assert_eq!(
		refuse("podup-egress 1\nforward 3128 smtp.example.net 587\nlisten 3128\n"),
		refusal(2, TAKEN_REASON)
	);
}

/// Two forwards on the same port: the second line is refused.
#[test]
fn two_forwards_on_one_port_are_refused() {
	assert_eq!(
		refuse("podup-egress 1\nlisten 3128\nforward 587 a.example 25\nforward 587 b.example 26\n"),
		refusal(4, TAKEN_REASON)
	);
}

/// A forward takes one host, never a wildcard.
#[test]
fn a_wildcard_forward_is_refused() {
	assert_eq!(
		refuse("podup-egress 1\nlisten 3128\nforward 587 *.example.net 587\n"),
		refusal(3, "forward takes one host, not a wildcard")
	);
}

/// A directive that is not in the list is refused.
#[test]
fn an_unknown_directive_is_refused() {
	assert_eq!(
		refuse("podup-egress 1\nlisten 3128\ndeny example.org 443\n"),
		refusal(3, "unknown directive")
	);
}

/// 1024 lines with tokens are accepted; the 1025th is refused on its own line.
#[test]
fn the_file_may_hold_1024_lines_with_tokens() {
	let allow = "allow a.example 443\n";
	let full = rules(&allow.repeat(1022));
	assert_eq!(full.listen(), 3128);
	assert_eq!(
		refuse(&format!(
			"podup-egress 1\nlisten 3128\n{}",
			allow.repeat(1023)
		)),
		refusal(1025, "too many lines")
	);
}

/// `api.stripe.com` allows only that exact name on that exact port.
#[test]
fn an_exact_name_matches_only_itself() {
	let parsed = rules("allow api.stripe.com 443\n");
	assert!(parsed.permits(&name("api.stripe.com"), 443).is_some());
	assert_eq!(parsed.permits(&name("api.stripe.com"), 80), None);
	assert_eq!(parsed.permits(&name("evil-api.stripe.com"), 443), None);
	assert_eq!(
		parsed.permits(&name("api.stripe.com.evil.example"), 443),
		None
	);
	assert_eq!(parsed.permits(&name("stripe.com"), 443), None);
}

/// `*.pkg.example.org` covers names below it but not the domain itself.
#[test]
fn a_wildcard_matches_names_below_it_only() {
	let parsed = rules("allow *.pkg.example.org 443\n");
	assert!(parsed.permits(&name("a.pkg.example.org"), 443).is_some());
	assert!(parsed.permits(&name("a.b.pkg.example.org"), 443).is_some());
	assert_eq!(parsed.permits(&name("pkg.example.org"), 443), None);
	assert_eq!(parsed.permits(&name("xpkg.example.org"), 443), None);
	assert_eq!(
		parsed.permits(&name("pkg.example.org.evil.example"), 443),
		None
	);
}

/// Capitals in the file do not stop the rule from matching the lowercased name.
#[test]
fn a_capitalised_rule_matches_the_lowercased_name() {
	let parsed = rules("allow API.Example.ORG 443\n");
	assert!(parsed.permits(&name("api.example.org"), 443).is_some());
}

/// An address rule permits that address only, and a name never matches it.
#[test]
fn an_address_rule_matches_that_address_only() {
	let parsed = rules("allow 203.0.113.7 443\n");
	assert!(parsed.permits(&v4("203.0.113.7"), 443).is_some());
	assert_eq!(parsed.permits(&v4("203.0.113.8"), 443), None);
	let names = rules("allow example.org 443\n");
	assert_eq!(names.permits(&v4("203.0.113.7"), 443), None);
}

/// A matching `private` rule makes the permit private; a second rule can only add to it.
#[test]
fn private_is_true_when_any_matching_rule_is_private() {
	let single = rules("allow db.example 5432 private\n");
	assert_eq!(
		single.permits(&name("db.example"), 5432),
		Some(Permit { private: true })
	);
	let both = rules("allow db.example 5432\nallow db.example 5432 private\n");
	assert_eq!(
		both.permits(&name("db.example"), 5432),
		Some(Permit { private: true })
	);
}

/// A wildcard that is not private does not make a private exact rule public.
#[test]
fn private_follows_the_rule_that_matches() {
	let parsed = rules("allow *.example 5432\nallow db.example 5432 private\n");
	assert_eq!(
		parsed.permits(&name("c.example"), 5432),
		Some(Permit { private: false })
	);
	assert_eq!(
		parsed.permits(&name("db.example"), 5432),
		Some(Permit { private: true })
	);
}
