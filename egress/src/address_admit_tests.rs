use super::*;

/// The reason an address is refused, read from the text of the address.
fn why(text: &str) -> Option<Refused> {
	refusal(text.parse().expect("an address"))
}

/// The addresses the texts give.
fn ips(texts: &[&str]) -> Vec<IpAddr> {
	texts
		.iter()
		.map(|text| text.parse().expect("an address"))
		.collect()
}

/// A private destination reaches the private and the shared addresses, in the order they came.
#[test]
fn private_lifts_private_and_shared() {
	assert_eq!(
		admit(
			&ips(&[
				"10.0.0.5",
				"100.64.0.1",
				"192.168.1.9",
				"172.16.0.1",
				"fd00::1"
			]),
			true
		),
		Ok(ips(&[
			"10.0.0.5",
			"100.64.0.1",
			"192.168.1.9",
			"172.16.0.1",
			"fd00::1"
		]))
	);
}

/// A private destination does not reach the machine itself, in either IP version.
#[test]
fn private_does_not_reach_the_machine() {
	assert_eq!(
		admit(&ips(&["127.0.0.1"]), true),
		Err(Denied::Address(Refused::Loopback))
	);
	assert_eq!(
		admit(&ips(&["::1"]), true),
		Err(Denied::Address(Refused::Loopback))
	);
	assert_eq!(
		admit(&ips(&["::ffff:127.0.0.1"]), true),
		Err(Denied::Address(Refused::Loopback))
	);
}

/// A private destination does not reach the link, where the cloud metadata address lives.
#[test]
fn private_does_not_reach_the_link() {
	assert_eq!(
		admit(&ips(&["169.254.169.254"]), true),
		Err(Denied::Address(Refused::LinkLocal))
	);
	assert_eq!(
		admit(&ips(&["fe80::1"]), true),
		Err(Denied::Address(Refused::LinkLocal))
	);
}

/// A private destination does not reach the reserved or the translated ranges.
#[test]
fn private_does_not_reach_reserved_or_translated() {
	assert_eq!(
		admit(&ips(&["240.0.0.1"]), true),
		Err(Denied::Address(Refused::Reserved))
	);
	assert_eq!(
		admit(&ips(&["192.0.0.1"]), true),
		Err(Denied::Address(Refused::Reserved))
	);
	assert_eq!(
		admit(&ips(&["64:ff9b:1::1"]), true),
		Err(Denied::Address(Refused::Translated))
	);
	assert_eq!(
		admit(&ips(&["::ffff:0:7f00:1"]), true),
		Err(Denied::Address(Refused::Loopback))
	);
}

/// A private destination still refuses the addresses that stand for no host or for a group.
#[test]
fn private_still_refuses_what_is_no_destination() {
	assert_eq!(
		admit(&ips(&["0.0.0.0"]), true),
		Err(Denied::Address(Refused::Unspecified))
	);
	assert_eq!(
		admit(&ips(&["203.0.113.7", "224.0.0.1"]), true),
		Err(Denied::Address(Refused::Multicast))
	);
	assert_eq!(
		admit(&ips(&["::ffff:224.0.0.1"]), true),
		Err(Denied::Address(Refused::Multicast))
	);
}

/// One address outside the private networks refuses a private name as a whole.
#[test]
fn private_name_with_one_outside_address_is_refused() {
	assert_eq!(
		admit(&ips(&["10.0.0.5", "127.0.0.1"]), true),
		Err(Denied::Address(Refused::Loopback))
	);
	assert_eq!(
		admit(&ips(&["10.0.0.5", "0.0.0.0", "224.0.0.1"]), true),
		Err(Denied::Address(Refused::Unspecified))
	);
}

/// A mapped private address is unmapped and kept as the IPv4 address.
#[test]
fn private_keeps_an_unmapped_private_address() {
	assert_eq!(
		admit(&ips(&["::ffff:10.0.0.5"]), true),
		Ok(ips(&["10.0.0.5"]))
	);
}

/// A private destination may resolve to a public address.
#[test]
fn private_accepts_a_public_address() {
	assert_eq!(
		admit(&ips(&["203.0.113.7"]), true),
		Ok(ips(&["203.0.113.7"]))
	);
}

/// Without the private flag every reason refuses the caller's destination.
#[test]
fn public_destination_refuses_every_reason() {
	assert_eq!(
		admit(&ips(&["0.0.0.0"]), false),
		Err(Denied::Address(Refused::Unspecified))
	);
	assert_eq!(
		admit(&ips(&["169.254.1.1"]), false),
		Err(Denied::Address(Refused::LinkLocal))
	);
	assert_eq!(
		admit(&ips(&["100.64.0.1"]), false),
		Err(Denied::Address(Refused::Shared))
	);
	assert_eq!(
		admit(&ips(&["240.0.0.1"]), false),
		Err(Denied::Address(Refused::Reserved))
	);
	assert_eq!(
		admit(&ips(&["64:ff9b:1::1"]), false),
		Err(Denied::Address(Refused::Translated))
	);
	assert_eq!(
		admit(&ips(&["224.0.0.1"]), false),
		Err(Denied::Address(Refused::Multicast))
	);
	assert_eq!(
		admit(&ips(&["203.0.113.7", "::ffff:0:7f00:1"]), false),
		Err(Denied::Address(Refused::Loopback))
	);
}

/// The translated form carries each IPv4 reason, and the public one carries none.
#[test]
fn translated_form_carries_each_ipv4_reason() {
	assert_eq!(why("::ffff:0:0:0"), Some(Refused::Unspecified));
	assert_eq!(why("::ffff:0:e000:1"), Some(Refused::Multicast));
	assert_eq!(why("::ffff:0:6440:1"), Some(Refused::Shared));
	assert_eq!(why("::ffff:0:c000:1"), Some(Refused::Reserved));
	assert_eq!(why("::ffff:0:a00:5"), Some(Refused::Private));
	assert_eq!(why("::ffff:0:808:808"), None);
}

/// A translated public address is kept in its own form and not merged with the IPv4 inside.
#[test]
fn translated_public_address_is_kept_as_it_is() {
	assert_eq!(
		admit(&ips(&["::ffff:0:cb00:7107", "203.0.113.7"]), false),
		Ok(ips(&["::ffff:0:cb00:7107", "203.0.113.7"]))
	);
}

/// An unmapped address takes the place of the mapped one in the result.
#[test]
fn unmapped_address_takes_the_place_of_the_mapped_one() {
	assert_eq!(
		admit(&ips(&["::ffff:203.0.113.7", "2606:4700:4700::1111"]), false),
		Ok(ips(&["203.0.113.7", "2606:4700:4700::1111"]))
	);
}

/// Exactly the ceiling of distinct addresses is kept in full.
#[test]
fn exactly_max_addresses_are_all_kept() {
	let mut names: Vec<String> = Vec::new();
	for n in 1..=MAX_ADDRESSES {
		names.push(format!("203.0.113.{n}"));
	}
	let names: Vec<&str> = names.iter().map(String::as_str).collect();
	assert_eq!(admit(&ips(&names), false), Ok(ips(&names)));
}

/// Repeated addresses do not use up the ceiling of distinct ones.
#[test]
fn repeats_do_not_use_up_the_ceiling() {
	let mut copies: Vec<&str> = vec!["203.0.113.1"; 16];
	copies.push("203.0.113.2");
	assert_eq!(
		admit(&ips(&copies), false),
		Ok(ips(&["203.0.113.1", "203.0.113.2"]))
	);

	let mut many: Vec<String> = vec!["203.0.113.1".to_string(), "203.0.113.1".to_string()];
	for n in 2..=20 {
		many.push(format!("203.0.113.{n}"));
	}
	let many: Vec<&str> = many.iter().map(String::as_str).collect();
	let expected: Vec<String> = (1..=MAX_ADDRESSES)
		.map(|n| format!("203.0.113.{n}"))
		.collect();
	let expected: Vec<&str> = expected.iter().map(String::as_str).collect();
	assert_eq!(admit(&ips(&many), false), Ok(ips(&expected)));
}

/// A private destination does not reach the metadata address in a mapped or a NAT64 form.
#[test]
fn private_does_not_reach_metadata_in_another_form() {
	assert_eq!(
		admit(&ips(&["::ffff:169.254.169.254"]), true),
		Err(Denied::Address(Refused::LinkLocal))
	);
	assert_eq!(
		admit(&ips(&["64:ff9b::a9fe:a9fe"]), true),
		Err(Denied::Address(Refused::LinkLocal))
	);
}

/// A private destination does not reach the machine itself in a NAT64 or a 6to4 form.
#[test]
fn private_does_not_reach_the_machine_in_another_form() {
	assert_eq!(
		admit(&ips(&["64:ff9b::7f00:1"]), true),
		Err(Denied::Address(Refused::Loopback))
	);
	assert_eq!(
		admit(&ips(&["2002:7f00:1::1"]), true),
		Err(Denied::Address(Refused::Loopback))
	);
}

/// A translated private address is refused for a public destination.
#[test]
fn public_destination_refuses_a_translated_private_address() {
	assert_eq!(
		admit(&ips(&["::ffff:0:a00:1"]), false),
		Err(Denied::Address(Refused::Private))
	);
}

/// A private destination keeps a private address that sits inside a translated form, in that form.
#[test]
fn private_keeps_a_translated_private_address_in_its_form() {
	assert_eq!(
		admit(&ips(&["::ffff:0:a00:5"]), true),
		Ok(ips(&["::ffff:0:a00:5"]))
	);
	assert_eq!(
		admit(&ips(&["64:ff9b::a00:1"]), true),
		Ok(ips(&["64:ff9b::a00:1"]))
	);
}

/// A private name may resolve to a public address together with a private one, in order.
#[test]
fn private_name_may_mix_public_and_private_addresses() {
	assert_eq!(
		admit(&ips(&["203.0.113.7", "10.0.0.5"]), true),
		Ok(ips(&["203.0.113.7", "10.0.0.5"]))
	);
}

/// A mapped shared address is lifted for a private destination and kept unmapped.
#[test]
fn private_lifts_a_mapped_shared_address() {
	assert_eq!(
		admit(&ips(&["::ffff:100.64.0.1"]), true),
		Ok(ips(&["100.64.0.1"]))
	);
}

/// The plain and the mapped form of one private address are kept once, whichever comes first.
#[test]
fn plain_and_mapped_forms_of_one_address_are_kept_once() {
	assert_eq!(
		admit(&ips(&["10.0.0.5", "::ffff:10.0.0.5"]), true),
		Ok(ips(&["10.0.0.5"]))
	);
	assert_eq!(
		admit(&ips(&["::ffff:10.0.0.5", "10.0.0.5"]), true),
		Ok(ips(&["10.0.0.5"]))
	);
}

/// The ceiling does not hide a refused loopback address that follows a full private name.
#[test]
fn ceiling_does_not_hide_a_refused_address_of_a_private_name() {
	let mut names: Vec<String> = Vec::new();
	for n in 1..=MAX_ADDRESSES {
		names.push(format!("10.0.0.{n}"));
	}
	names.push("127.0.0.1".to_string());
	let names: Vec<&str> = names.iter().map(String::as_str).collect();
	assert_eq!(
		admit(&ips(&names), true),
		Err(Denied::Address(Refused::Loopback))
	);
}

/// A private name with more than the ceiling of private addresses keeps the first sixteen in order.
#[test]
fn ceiling_holds_for_a_private_name() {
	let mut names: Vec<String> = Vec::new();
	for n in 1..=20 {
		names.push(format!("10.0.0.{n}"));
	}
	let names: Vec<&str> = names.iter().map(String::as_str).collect();
	let expected: Vec<String> = (1..=MAX_ADDRESSES).map(|n| format!("10.0.0.{n}")).collect();
	let expected: Vec<&str> = expected.iter().map(String::as_str).collect();
	assert_eq!(admit(&ips(&names), true), Ok(ips(&expected)));
}

/// A refused address in the first place refuses a long public name without keeping any of it.
#[test]
fn refused_first_address_refuses_a_long_name() {
	let mut names: Vec<String> = vec!["127.0.0.1".to_string()];
	for n in 1..=20 {
		names.push(format!("203.0.113.{n}"));
	}
	let names: Vec<&str> = names.iter().map(String::as_str).collect();
	assert_eq!(
		admit(&ips(&names), false),
		Err(Denied::Address(Refused::Loopback))
	);
}

/// The translated and the mapped form of one address are two separate addresses in the result.
#[test]
fn translated_and_mapped_forms_of_one_address_are_two_addresses() {
	assert_eq!(
		admit(&ips(&["::ffff:0:cb00:7107", "::ffff:cb00:7107"]), false),
		Ok(ips(&["::ffff:0:cb00:7107", "203.0.113.7"]))
	);
}

/// A private destination does not reach a cloud metadata address, in any form that carries it.
#[test]
fn private_does_not_reach_a_metadata_address() {
	for text in [
		"fd00:ec2::254",
		"fd00:ec2::23",
		"fd20:ce::254",
		"100.100.100.200",
		"::ffff:100.100.100.200",
		"::ffff:0:6464:64c8",
		"64:ff9b::6464:64c8",
		"2002:6464:64c8::1",
		"168.63.129.16",
		"::ffff:168.63.129.16",
		"::ffff:0:a83f:8110",
		"64:ff9b::a83f:8110",
		"2002:a83f:8110::1",
	] {
		assert_eq!(why(text), Some(Refused::Metadata), "{text}");
		for private in [true, false] {
			assert_eq!(
				admit(&ips(&["10.0.0.5", text]), private),
				Err(Denied::Address(if private {
					Refused::Metadata
				} else {
					Refused::Private
				})),
				"{text}"
			);
			assert_eq!(
				admit(&ips(&[text]), private),
				Err(Denied::Address(Refused::Metadata)),
				"{text}"
			);
		}
	}
}

/// The addresses next to the metadata ones are still lifted for a private destination.
#[test]
fn private_still_reaches_the_neighbours_of_a_metadata_address() {
	let neighbours = [
		"10.0.0.5",
		"100.100.100.199",
		"100.100.100.201",
		"fd00:ec2::24",
		"fd00:ec2::253",
		"fd20:ce::255",
	];
	assert_eq!(admit(&ips(&neighbours), true), Ok(ips(&neighbours)));
	assert_eq!(why("168.63.129.15"), None);
	assert_eq!(why("168.63.129.17"), None);
}
