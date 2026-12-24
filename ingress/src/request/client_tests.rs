use super::*;
use crate::request::head;

fn ip(text: &str) -> IpAddr {
	text.parse().unwrap()
}

fn who(peer: &str, lines: &str) -> (IpAddr, bool) {
	let bytes = format!("GET / HTTP/1.1\r\nHost: a\r\n{lines}\r\n");
	let raw = head::read(bytes.as_bytes(), None, None).unwrap().unwrap();
	let trusted = [Net::parse("10.0.0.0/8").unwrap()];
	identify(&trusted, ip(peer), &raw.fields)
}

#[test]
fn an_untrusted_peer_is_the_client() {
	let got = who("1.1.1.1", "X-Forwarded-For: 9.9.9.9\r\n");
	assert_eq!(got, (ip("1.1.1.1"), false));
}

#[test]
fn the_rightmost_untrusted_entry_wins() {
	for lines in [
		"X-Forwarded-For: 6.6.6.6, 9.9.9.9, 10.0.0.2\r\n",
		"X-Forwarded-For: 6.6.6.6\r\nX-Forwarded-For: 9.9.9.9, 10.0.0.2\r\n",
	] {
		assert_eq!(who("10.0.0.1", lines), (ip("9.9.9.9"), true), "{lines:?}");
	}
}

#[test]
fn a_chain_that_names_no_one_leaves_the_peer() {
	for lines in [
		"X-Forwarded-For: junk\r\n",
		"X-Forwarded-For: 9.9.9.9, junk, 10.0.0.2\r\n",
		"X-Forwarded-For: 10.0.0.3\r\n",
		"Forwarded: for=9.9.9.9\r\n",
	] {
		assert_eq!(who("10.0.0.1", lines), (ip("10.0.0.1"), true), "{lines:?}");
	}
}

#[test]
fn a_request_with_bad_framing_still_names_its_client() {
	let lines = "X-Forwarded-For: 6.6.6.6\r\nContent-Length: 1\r\nTransfer-Encoding: chunked\r\n";
	assert_eq!(who("10.0.0.1", lines), (ip("6.6.6.6"), true));
}

#[test]
fn mapped_proxy_addresses_are_equivalent() {
	let chain = "6.6.6.6, 9.9.9.9, 10.0.0.2";
	let native = who("10.0.0.1", &format!("X-Forwarded-For: {chain}\r\n"));
	assert_eq!(native, (ip("9.9.9.9"), true));
	assert_eq!(
		who("::ffff:10.0.0.1", &format!("X-Forwarded-For: {chain}\r\n")),
		native
	);
	assert_eq!(
		who(
			"10.0.0.1",
			"X-Forwarded-For: 6.6.6.6, ::ffff:9.9.9.9, ::ffff:10.0.0.2\r\n"
		),
		native
	);
	assert_eq!(
		who("::ffff:1.1.1.1", "X-Forwarded-For: 9.9.9.9\r\n"),
		(ip("1.1.1.1"), false)
	);
}

#[test]
fn invalid_chain_elements_stop_identity_walk() {
	for lines in [
		"X-Forwarded-For: 6.6.6.6, , 10.0.0.2\r\n",
		"X-Forwarded-For: 6.6.6.6, 9.9.9.9:80, 10.0.0.2\r\n",
		"X-Forwarded-For: 6.6.6.6, fe80::1%eth0, 10.0.0.2\r\n",
		"X-Forwarded-For: 6.6.6.6, 10.0.0.2, junk\r\n",
	] {
		assert_eq!(who("10.0.0.1", lines), (ip("10.0.0.1"), true), "{lines:?}");
	}
}

#[test]
fn a_forwarded_value_that_is_not_utf8_names_no_one() {
	let raw = head::read(
		b"GET / HTTP/1.1\r\nHost: a\r\nX-Forwarded-For: \xff\r\n\r\n",
		None,
		None,
	)
	.unwrap()
	.unwrap();
	let trusted = [Net::parse("10.0.0.0/8").unwrap()];
	assert_eq!(
		identify(&trusted, ip("10.0.0.1"), &raw.fields),
		(ip("10.0.0.1"), true)
	);
}

#[test]
fn a_trusted_ipv6_network_names_the_client_by_its_forwarded_address() {
	let bytes = b"GET / HTTP/1.1\r\nHost: a\r\nX-Forwarded-For: 203.0.113.7\r\n\r\n";
	let raw = head::read(bytes, None, None).unwrap().unwrap();
	let trusted = [Net::parse("fd00::/8").unwrap()];
	assert_eq!(
		identify(&trusted, ip("fd00::1"), &raw.fields),
		(ip("203.0.113.7"), true)
	);
}
