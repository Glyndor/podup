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

/// The whole 0.0.0.0/8 range stands for no host at all.
#[test]
fn ipv4_unspecified_is_refused() {
	assert_eq!(why("0.0.0.0"), Some(Refused::Unspecified));
	assert_eq!(why("0.1.2.3"), Some(Refused::Unspecified));
}

/// The three private IPv4 ranges are refused, and the addresses next to them are not.
#[test]
fn ipv4_private_is_refused() {
	assert_eq!(why("10.0.0.1"), Some(Refused::Private));
	assert_eq!(why("10.255.255.255"), Some(Refused::Private));
	assert_eq!(why("172.16.0.1"), Some(Refused::Private));
	assert_eq!(why("172.31.255.255"), Some(Refused::Private));
	assert_eq!(why("192.168.0.1"), Some(Refused::Private));
	assert_eq!(why("192.168.255.255"), Some(Refused::Private));
	assert_eq!(why("9.255.255.255"), None);
	assert_eq!(why("11.0.0.0"), None);
	assert_eq!(why("172.15.255.255"), None);
	assert_eq!(why("172.32.0.0"), None);
	assert_eq!(why("192.167.255.255"), None);
	assert_eq!(why("192.169.0.0"), None);
}

/// The shared range is refused, and the addresses on both sides of it are not.
#[test]
fn ipv4_shared_is_refused() {
	assert_eq!(why("100.64.0.0"), Some(Refused::Shared));
	assert_eq!(why("100.127.255.255"), Some(Refused::Shared));
	assert_eq!(why("100.63.255.255"), None);
	assert_eq!(why("100.128.0.0"), None);
}

/// The loopback range is refused, and the addresses on both sides of it are not.
#[test]
fn ipv4_loopback_is_refused() {
	assert_eq!(why("127.0.0.1"), Some(Refused::Loopback));
	assert_eq!(why("127.255.255.255"), Some(Refused::Loopback));
	assert_eq!(why("126.255.255.255"), None);
	assert_eq!(why("128.0.0.0"), None);
}

/// The link-local range is refused, the metadata address with it, and the neighbours are not.
#[test]
fn ipv4_link_local_is_refused() {
	assert_eq!(why("169.254.0.1"), Some(Refused::LinkLocal));
	assert_eq!(why("169.254.169.254"), Some(Refused::LinkLocal));
	assert_eq!(why("169.254.170.2"), Some(Refused::LinkLocal));
	assert_eq!(why("169.253.255.255"), None);
	assert_eq!(why("169.255.0.0"), None);
}

/// The reserved IPv4 ranges are refused, and the addresses next to them are not.
#[test]
fn ipv4_reserved_is_refused() {
	assert_eq!(why("192.0.0.1"), Some(Refused::Reserved));
	assert_eq!(why("198.18.0.1"), Some(Refused::Reserved));
	assert_eq!(why("198.19.255.255"), Some(Refused::Reserved));
	assert_eq!(why("240.0.0.1"), Some(Refused::Reserved));
	assert_eq!(why("255.255.255.255"), Some(Refused::Reserved));
	assert_eq!(why("192.0.1.0"), None);
	assert_eq!(why("198.17.255.255"), None);
	assert_eq!(why("198.20.0.0"), None);
}

/// The multicast range is refused, and the address below it is not.
#[test]
fn ipv4_multicast_is_refused() {
	assert_eq!(why("224.0.0.1"), Some(Refused::Multicast));
	assert_eq!(why("239.255.255.255"), Some(Refused::Multicast));
	assert_eq!(why("223.255.255.255"), None);
}

/// An address on the public internet is not refused.
#[test]
fn ipv4_public_is_not_refused() {
	assert_eq!(why("1.1.1.1"), None);
	assert_eq!(why("8.8.8.8"), None);
	assert_eq!(why("203.0.113.7"), None);
	assert_eq!(why("93.184.216.34"), None);
}

/// The unspecified and the loopback IPv6 addresses are refused.
#[test]
fn ipv6_unspecified_and_loopback_are_refused() {
	assert_eq!(why("::"), Some(Refused::Unspecified));
	assert_eq!(why("::1"), Some(Refused::Loopback));
}

/// An IPv4-mapped address is refused for the IPv4 address it carries.
#[test]
fn ipv6_ipv4_mapped_follows_the_ipv4_inside() {
	assert_eq!(why("::ffff:127.0.0.1"), Some(Refused::Loopback));
	assert_eq!(why("::ffff:10.0.0.1"), Some(Refused::Private));
	assert_eq!(why("::ffff:169.254.169.254"), Some(Refused::LinkLocal));
	assert_eq!(why("::ffff:8.8.8.8"), None);
}

/// An IPv4-compatible address carries no IPv4 address the proxy could use, so it is reserved.
#[test]
fn ipv6_ipv4_compatible_is_reserved() {
	assert_eq!(why("::2"), Some(Refused::Reserved));
	assert_eq!(why("::7f00:1"), Some(Refused::Reserved));
	assert_eq!(why("::808:808"), Some(Refused::Reserved));
}

/// A NAT64 address is refused for the IPv4 address it carries, and the local-use prefix is translated.
#[test]
fn ipv6_nat64_follows_the_ipv4_inside() {
	assert_eq!(why("64:ff9b::7f00:1"), Some(Refused::Loopback));
	assert_eq!(why("64:ff9b::a00:1"), Some(Refused::Private));
	assert_eq!(why("64:ff9b::808:808"), None);
	assert_eq!(why("64:ff9b:1::1"), Some(Refused::Translated));
	assert_eq!(why("64:ff9b:1:ffff::1"), Some(Refused::Translated));
	assert_eq!(why("64:ff9b:2::1"), None);
}

/// A 6to4 address is refused for the IPv4 address it carries.
#[test]
fn ipv6_6to4_follows_the_ipv4_inside() {
	assert_eq!(why("2002:7f00:1::1"), Some(Refused::Loopback));
	assert_eq!(why("2002:a00:1::1"), Some(Refused::Private));
	assert_eq!(why("2002:808:808::1"), None);
}

/// The Teredo prefix is reserved, and the addresses next to it are not.
#[test]
fn ipv6_teredo_is_reserved() {
	assert_eq!(why("2001:0:1::1"), Some(Refused::Reserved));
	assert_eq!(why("2001::1"), Some(Refused::Reserved));
	assert_eq!(why("2001:1::1"), None);
	assert_eq!(why("2001:db8::1"), None);
}

/// The unique local and the site local IPv6 ranges are refused, and the address below them is not.
#[test]
fn ipv6_private_is_refused() {
	assert_eq!(why("fc00::1"), Some(Refused::Private));
	assert_eq!(why("fd00:ec2::1"), Some(Refused::Private));
	assert_eq!(why("fdff:ffff::1"), Some(Refused::Private));
	assert_eq!(why("fec0::1"), Some(Refused::Private));
	assert_eq!(why("feff::1"), Some(Refused::Private));
	assert_eq!(why("fbff::1"), None);
}

/// The IPv6 link-local range is refused.
#[test]
fn ipv6_link_local_is_refused() {
	assert_eq!(why("fe80::1"), Some(Refused::LinkLocal));
	assert_eq!(why("febf::1"), Some(Refused::LinkLocal));
}

/// The IPv6 multicast range is refused.
#[test]
fn ipv6_multicast_is_refused() {
	assert_eq!(why("ff00::1"), Some(Refused::Multicast));
	assert_eq!(why("ff02::1"), Some(Refused::Multicast));
	assert_eq!(why("ffff::1"), Some(Refused::Multicast));
}

/// An IPv6 address on the public internet is not refused.
#[test]
fn ipv6_public_is_not_refused() {
	assert_eq!(why("2606:4700:4700::1111"), None);
	assert_eq!(why("2a00:1450:4001::1"), None);
}

/// Every reason carries its own word for the log.
#[test]
fn every_reason_has_its_word() {
	assert_eq!(Refused::Unspecified.as_str(), "unspecified");
	assert_eq!(Refused::Loopback.as_str(), "loopback");
	assert_eq!(Refused::Private.as_str(), "private");
	assert_eq!(Refused::Shared.as_str(), "shared");
	assert_eq!(Refused::LinkLocal.as_str(), "link_local");
	assert_eq!(Refused::Multicast.as_str(), "multicast");
	assert_eq!(Refused::Reserved.as_str(), "reserved");
	assert_eq!(Refused::Translated.as_str(), "translated");
	assert_eq!(Refused::Metadata.as_str(), "metadata");
}

/// An IPv4-mapped address is judged by the IPv4 address it carries, whatever the reason.
#[test]
fn ipv6_ipv4_mapped_carries_every_ipv4_reason() {
	for (text, reason) in [
		("::ffff:100.64.0.1", Refused::Shared),
		("::ffff:0.0.0.0", Refused::Unspecified),
		("::ffff:224.0.0.1", Refused::Multicast),
		("::ffff:240.0.0.1", Refused::Reserved),
		("::ffff:192.0.0.1", Refused::Reserved),
	] {
		assert_eq!(why(text), Some(reason), "{text}");
	}
}

/// A NAT64 address is judged by the IPv4 address it carries, whatever the reason.
#[test]
fn ipv6_nat64_carries_every_ipv4_reason() {
	for (text, reason) in [
		("64:ff9b::169.254.169.254", Refused::LinkLocal),
		("64:ff9b::100.64.0.1", Refused::Shared),
		("64:ff9b::", Refused::Unspecified),
	] {
		assert_eq!(why(text), Some(reason), "{text}");
	}
}

/// A 6to4 address is judged by the IPv4 address it carries, whatever the reason.
#[test]
fn ipv6_6to4_carries_every_ipv4_reason() {
	for (text, reason) in [
		("2002:a9fe:a9fe::1", Refused::LinkLocal),
		("2002:6440:1::1", Refused::Shared),
		("2002::", Refused::Unspecified),
		("2002:efff:ffff::1", Refused::Multicast),
	] {
		assert_eq!(why(text), Some(reason), "{text}");
	}
}

/// A prefix that only looks like a mapped or a NAT64 one carries no IPv4 address.
#[test]
fn ipv6_prefixes_that_only_look_like_those_carry_nothing() {
	for text in [
		"64:ff9b:0:1::7f00:1",
		"64:ff9b:0:0:0:ffff::1",
		"::1:ffff:7f00:1",
	] {
		assert_eq!(why(text), None, "{text}");
	}
}

/// The local-use NAT64 prefix is refused whatever it carries.
#[test]
fn ipv6_nat64_local_use_is_translated() {
	assert_eq!(why("64:ff9b:1::7f00:1"), Some(Refused::Translated));
}

/// The edges of the reserved IPv4 range and of the private IPv6 ranges are judged as they should be.
#[test]
fn ipv4_and_ipv6_edges_are_judged_as_they_should_be() {
	for (text, reason) in [
		("192.0.0.255", Some(Refused::Reserved)),
		("fe7f:ffff::1", None),
		("fec0::", Some(Refused::Private)),
		("fe80::", Some(Refused::LinkLocal)),
		("fc00::", Some(Refused::Private)),
	] {
		assert_eq!(why(text), reason, "{text}");
	}
}

/// An IPv4-translated address is refused for the IPv4 address it carries.
#[test]
fn ipv6_ipv4_translated_follows_the_ipv4_inside() {
	assert_eq!(why("::ffff:0:7f00:1"), Some(Refused::Loopback));
	assert_eq!(why("::ffff:0:a00:1"), Some(Refused::Private));
	assert_eq!(why("::ffff:0:a9fe:a9fe"), Some(Refused::LinkLocal));
	assert_eq!(why("::ffff:0:808:808"), None);
}

/// The addresses next to the IPv4-translated form are judged as they were.
#[test]
fn ipv6_ipv4_translated_neighbours_are_unchanged() {
	assert_eq!(why("::ffff:1:7f00:1"), None);
	assert_eq!(why("::1:ffff:0:7f00:1"), None);
	assert_eq!(why("::ffff:7f00:1"), Some(Refused::Loopback));
	assert_eq!(why("::7f00:1"), Some(Refused::Reserved));
}

/// A name that resolved to no address is not used.
#[test]
fn admit_with_no_address_is_denied() {
	assert_eq!(admit(&[], false), Err(Denied::Empty));
	assert_eq!(admit(&[], true), Err(Denied::Empty));
}

/// A name that resolved to public addresses is used, in the order they came.
#[test]
fn admit_keeps_public_addresses_in_order() {
	assert_eq!(
		admit(&ips(&["203.0.113.7", "2606:4700:4700::1111"]), false),
		Ok(ips(&["203.0.113.7", "2606:4700:4700::1111"]))
	);
}

/// One refused address refuses the whole name, wherever it sits in the list.
#[test]
fn admit_refuses_the_whole_name() {
	assert_eq!(
		admit(&ips(&["203.0.113.7", "127.0.0.1"]), false),
		Err(Denied::Address(Refused::Loopback))
	);
	assert_eq!(
		admit(&ips(&["127.0.0.1", "203.0.113.7"]), false),
		Err(Denied::Address(Refused::Loopback))
	);
	assert_eq!(
		admit(&ips(&["203.0.113.7", "203.0.113.8", "10.0.0.1"]), false),
		Err(Denied::Address(Refused::Private))
	);
}

/// The first refused address in the list gives the reason.
#[test]
fn admit_takes_the_first_refused_address() {
	assert_eq!(
		admit(&ips(&["10.0.0.1", "127.0.0.1"]), false),
		Err(Denied::Address(Refused::Private))
	);
	assert_eq!(
		admit(&ips(&["127.0.0.1", "10.0.0.1"]), false),
		Err(Denied::Address(Refused::Loopback))
	);
}

/// With a private destination the private addresses are let through, and the loopback is not.
#[test]
fn admit_private_lets_only_private_destinations_through() {
	assert_eq!(
		admit(
			&ips(&["10.0.0.5", "127.0.0.1", "fd00::1", "169.254.1.1"]),
			true
		),
		Err(Denied::Address(Refused::Loopback))
	);
	assert_eq!(
		admit(&ips(&["10.0.0.5", "fd00::1"]), true),
		Ok(ips(&["10.0.0.5", "fd00::1"]))
	);
}

/// With a private destination the addresses that are never a destination are still refused.
#[test]
fn admit_private_still_refuses_what_is_no_destination() {
	assert_eq!(
		admit(&ips(&["10.0.0.5", "0.0.0.0"]), true),
		Err(Denied::Address(Refused::Unspecified))
	);
	assert_eq!(
		admit(&ips(&["224.0.0.1"]), true),
		Err(Denied::Address(Refused::Multicast))
	);
	assert_eq!(
		admit(&ips(&["::"]), true),
		Err(Denied::Address(Refused::Unspecified))
	);
	assert_eq!(
		admit(&ips(&["ff02::1"]), true),
		Err(Denied::Address(Refused::Multicast))
	);
}

/// An IPv4-mapped address is judged, and kept, as the IPv4 address it carries.
#[test]
fn admit_unmaps_ipv4_mapped_addresses() {
	assert_eq!(
		admit(&ips(&["::ffff:203.0.113.7"]), false),
		Ok(ips(&["203.0.113.7"]))
	);
	assert_eq!(
		admit(&ips(&["::ffff:127.0.0.1"]), false),
		Err(Denied::Address(Refused::Loopback))
	);
	assert_eq!(
		admit(&ips(&["203.0.113.7", "::ffff:203.0.113.7"]), false),
		Ok(ips(&["203.0.113.7"]))
	);
}

/// A repeated address is kept once, at the first place it came.
#[test]
fn admit_keeps_a_repeated_address_once() {
	assert_eq!(
		admit(&ips(&["203.0.113.8", "203.0.113.7", "203.0.113.8"]), false),
		Ok(ips(&["203.0.113.8", "203.0.113.7"]))
	);
}

/// Only the first `MAX_ADDRESSES` addresses are kept.
#[test]
fn admit_keeps_at_most_max_addresses() {
	let names: Vec<String> = (1..=20).map(|n| format!("203.0.113.{n}")).collect();
	let names: Vec<&str> = names.iter().map(String::as_str).collect();
	assert_eq!(admit(&ips(&names), false), Ok(ips(&names[..MAX_ADDRESSES])));
}

/// Every address is judged before the ceiling drops any of them.
#[test]
fn admit_judges_every_address_before_the_ceiling() {
	let mut names: Vec<String> = (1..=20).map(|n| format!("203.0.113.{n}")).collect();
	names.push("127.0.0.1".to_string());
	let names: Vec<&str> = names.iter().map(String::as_str).collect();
	assert_eq!(
		admit(&ips(&names), false),
		Err(Denied::Address(Refused::Loopback))
	);
}
