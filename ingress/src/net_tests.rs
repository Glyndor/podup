use super::*;

fn ip(text: &str) -> IpAddr {
	text.parse().unwrap()
}

#[test]
fn a_network_holds_its_addresses_only() {
	let net = Net::parse("10.0.0.0/8").unwrap();
	assert!(net.contains(ip("10.2.3.4")));
	assert!(!net.contains(ip("11.0.0.1")));
	assert!(net.contains(ip("::ffff:10.0.0.1")));
	assert!(!net.contains(ip("::1")));
}

#[test]
fn an_address_alone_is_one_address() {
	let net = Net::parse("192.168.1.1").unwrap();
	assert!(net.contains(ip("192.168.1.1")));
	assert!(!net.contains(ip("192.168.1.2")));
}

#[test]
fn zero_bits_cover_the_family() {
	assert!(Net::parse("0.0.0.0/0").unwrap().contains(ip("8.8.8.8")));
	assert!(Net::parse("::/0").unwrap().contains(ip("2001:db8::1")));
}

#[test]
fn what_is_not_a_network_is_refused() {
	for text in [
		"10.0.0.1/8",
		"1.2.3.4/33",
		"::/129",
		"x",
		"1.2.3.4/",
		"1.2.3.4/+8",
	] {
		assert_eq!(Net::parse(text), None, "{text:?}");
	}
}

#[test]
fn a_full_length_ipv4_network_holds_its_one_address() {
	let net = Net::parse("255.255.255.255/32").unwrap();
	assert!(net.contains(ip("255.255.255.255")));
	assert!(!net.contains(ip("255.255.255.254")));
}

#[test]
fn a_full_length_ipv6_network_holds_its_one_address() {
	let net = Net::parse("2001:db8::1/128").unwrap();
	assert!(net.contains(ip("2001:db8::1")));
	assert!(!net.contains(ip("2001:db8::2")));
}

#[test]
fn a_zero_bit_network_holds_every_address_of_its_family() {
	let net = Net::parse("0.0.0.0/00").unwrap();
	assert!(net.contains(ip("1.2.3.4")));
	// Host bits must be zero, so a non-zero address with `/00` is not a network.
	assert!(Net::parse("10.0.0.0/00").is_none());
}

#[test]
fn a_network_with_two_slashes_is_not_a_network() {
	assert!(Net::parse("10.0.0.0/8/1").is_none());
}

#[test]
fn a_nine_bit_network_ends_inside_the_second_octet() {
	let net = Net::parse("10.0.0.0/9").unwrap();
	assert!(net.contains(ip("10.127.255.255")));
	assert!(!net.contains(ip("10.128.0.0")));
}

#[test]
fn an_ipv6_network_with_a_partial_prefix_ends_inside_a_group() {
	let net = Net::parse("2001:db8::/33").unwrap();
	assert!(net.contains(ip("2001:db8:7fff:ffff::1")));
	assert!(!net.contains(ip("2001:db8:8000::1")));
}

#[test]
fn an_ipv6_network_does_not_hold_a_mapped_ipv4_address() {
	let net = Net::parse("::/0").unwrap();
	assert!(!net.contains(ip("::ffff:8.8.8.8")));
}
