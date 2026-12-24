use super::*;

use std::net::SocketAddr;
use std::time::{Duration, Instant};

use crate::serve::testkit::{listener, quick, Fake};

/// The longest any single wait in these tests may take before the test fails.
const WAIT: Duration = Duration::from_secs(10);

fn ip(text: &str) -> IpAddr {
	text.parse().expect("the test address parses")
}

fn sock(text: &str) -> SocketAddr {
	text.parse().expect("the test socket address parses")
}

fn host_name(text: &str) -> Host {
	Host::Name(text.to_string())
}

/// Reaches port 443 with the quick limits.
async fn attempt(fake: &Fake, host: Host, private: bool) -> Result<(TcpStream, IpAddr), Unreached> {
	timeout(WAIT, reach(fake, &quick(), &host, 443, private))
		.await
		.expect("reach answers within the test wait")
}

#[tokio::test]
async fn a_name_is_looked_up_and_connected_to() {
	let (accepting, route) = listener().await;
	let fake = Fake::default()
		.name("example.org", &["93.184.216.34"])
		.route("93.184.216.34:443", route);

	let (_stream, address) = attempt(&fake, host_name("example.org"), false)
		.await
		.expect("the name is reached");

	assert_eq!(address, ip("93.184.216.34"));
	timeout(WAIT, accepting.accept())
		.await
		.expect("the listener accepts in time")
		.expect("the listener accepts");
	assert_eq!(fake.lookups(), 1);
	assert_eq!(fake.tried(), vec![sock("93.184.216.34:443")]);
}

#[tokio::test]
async fn an_address_is_not_looked_up() {
	let (_accepting, route) = listener().await;
	let fake = Fake::default().route("93.184.216.34:443", route);

	let (_stream, address) = attempt(&fake, Host::Address(ip("93.184.216.34")), false)
		.await
		.expect("the address is reached");

	assert_eq!(address, ip("93.184.216.34"));
	assert_eq!(fake.lookups(), 0);
}

#[tokio::test]
async fn the_next_address_is_tried_when_one_refuses() {
	let (_accepting, route) = listener().await;
	let fake = Fake::default()
		.name("example.org", &["93.184.216.34", "93.184.216.35"])
		.route("93.184.216.35:443", route);

	let (_stream, address) = attempt(&fake, host_name("example.org"), false)
		.await
		.expect("the second address is reached");

	assert_eq!(address, ip("93.184.216.35"));
	assert_eq!(
		fake.tried(),
		vec![sock("93.184.216.34:443"), sock("93.184.216.35:443")]
	);
}

#[tokio::test]
async fn a_name_with_one_private_address_is_refused_whole() {
	let (_accepting, route) = listener().await;
	let fake = Fake::default()
		.name("example.org", &["93.184.216.34", "10.1.2.3"])
		.route("93.184.216.34:443", route)
		.route("10.1.2.3:443", route);

	let err = attempt(&fake, host_name("example.org"), false)
		.await
		.expect_err("the name is refused");

	assert_eq!(err, Unreached::Address(Refused::Private));
	assert!(fake.tried().is_empty());
}

#[tokio::test]
async fn a_private_rule_reaches_a_private_address() {
	let (_accepting, route) = listener().await;
	let fake = Fake::default()
		.name("intranet.example", &["10.1.2.3"])
		.route("10.1.2.3:443", route);

	let (_stream, address) = attempt(&fake, host_name("intranet.example"), true)
		.await
		.expect("the private address is reached");

	assert_eq!(address, ip("10.1.2.3"));
}

#[tokio::test]
async fn a_private_rule_does_not_reach_the_loopback() {
	let fake = Fake::default().name("local.example", &["127.0.0.1"]);

	let err = attempt(&fake, host_name("local.example"), true)
		.await
		.expect_err("the loopback is refused");

	assert_eq!(err, Unreached::Address(Refused::Loopback));
	assert!(fake.tried().is_empty());
}

#[tokio::test]
async fn a_literal_address_is_judged_too() {
	let fake = Fake::default();

	let link_local = attempt(&fake, Host::Address(ip("169.254.169.254")), true)
		.await
		.expect_err("the link-local address is refused");
	let loopback = attempt(&fake, Host::Address(ip("127.0.0.1")), false)
		.await
		.expect_err("the loopback address is refused");

	assert_eq!(link_local, Unreached::Address(Refused::LinkLocal));
	assert_eq!(loopback, Unreached::Address(Refused::Loopback));
	assert!(fake.tried().is_empty());
}

#[tokio::test]
async fn a_mapped_address_is_judged_as_what_it_maps() {
	let fake = Fake::default().name("mapped.example", &["::ffff:127.0.0.1"]);

	let err = attempt(&fake, host_name("mapped.example"), false)
		.await
		.expect_err("the mapped loopback is refused");

	assert_eq!(err, Unreached::Address(Refused::Loopback));
}

#[tokio::test]
async fn a_name_that_does_not_resolve() {
	let fake = Fake::default();

	let err = attempt(&fake, host_name("missing.example"), false)
		.await
		.expect_err("the name does not resolve");

	assert_eq!(err, Unreached::Lookup);
}

#[tokio::test]
async fn a_name_with_no_address() {
	let fake = Fake::default().name("empty.example", &[]);

	let err = attempt(&fake, host_name("empty.example"), false)
		.await
		.expect_err("the name has no address");

	assert_eq!(err, Unreached::NoAddress);
}

#[tokio::test]
async fn a_slow_lookup_is_cut() {
	let fake = Fake::default()
		.name("slow.example", &["93.184.216.34"])
		.slow_lookup(Duration::from_secs(5));
	let started = Instant::now();

	let err = attempt(&fake, host_name("slow.example"), false)
		.await
		.expect_err("the lookup is cut");

	assert_eq!(err, Unreached::LookupTimeout);
	assert!(started.elapsed() < Duration::from_secs(3));
}

#[tokio::test]
async fn a_slow_connect_is_cut() {
	let (_accepting, route) = listener().await;
	let fake = Fake::default()
		.name("example.org", &["93.184.216.34"])
		.route("93.184.216.34:443", route)
		.slow_connect(Duration::from_secs(5));
	let started = Instant::now();

	let err = attempt(&fake, host_name("example.org"), false)
		.await
		.expect_err("the connection is cut");

	assert_eq!(err, Unreached::ConnectTimeout);
	assert!(started.elapsed() < Duration::from_secs(3));
}

#[tokio::test]
async fn the_connect_deadline_covers_every_address() {
	let fake = Fake::default()
		.name(
			"example.org",
			&["93.184.216.34", "93.184.216.35", "93.184.216.36"],
		)
		.slow_connect(Duration::from_millis(400));
	let limits = Limits {
		connect: Duration::from_millis(600),
		..quick()
	};

	let err = timeout(
		WAIT,
		reach(&fake, &limits, &host_name("example.org"), 443, false),
	)
	.await
	.expect("reach answers within the test wait")
	.expect_err("no address accepts in time");

	assert_eq!(err, Unreached::ConnectTimeout);
	assert_eq!(fake.tried().len(), 2);
}

#[tokio::test]
async fn no_address_accepts() {
	let fake = Fake::default().name("example.org", &["93.184.216.34"]);

	let err = attempt(&fake, host_name("example.org"), false)
		.await
		.expect_err("no address accepts");

	assert_eq!(err, Unreached::Connect);
}

#[test]
fn words_and_statuses() {
	let cases = [
		(Unreached::Lookup, "lookup", 502, false),
		(Unreached::LookupTimeout, "lookup_timeout", 504, false),
		(Unreached::NoAddress, "no_address", 502, false),
		(Unreached::Address(Refused::Private), "private", 403, true),
		(Unreached::Connect, "connect", 502, false),
		(Unreached::ConnectTimeout, "connect_timeout", 504, false),
	];
	for (reason, word, status, denied) in cases {
		assert_eq!(reason.reason(), word);
		assert_eq!(reason.status(), status);
		assert_eq!(reason.denied(), denied);
	}
}

#[tokio::test]
async fn a_private_literal_is_refused_without_the_private_rule() {
	let fake = Fake::default();

	let err = attempt(&fake, Host::Address(ip("10.1.2.3")), false)
		.await
		.expect_err("the private address is refused");

	assert_eq!(err, Unreached::Address(Refused::Private));
	assert!(fake.tried().is_empty());
	assert_eq!(fake.lookups(), 0);
}

#[tokio::test]
async fn a_private_literal_is_reached_with_the_private_rule() {
	let (_accepting, route) = listener().await;
	let fake = Fake::default().route("10.1.2.3:443", route);

	let (_stream, address) = attempt(&fake, Host::Address(ip("10.1.2.3")), true)
		.await
		.expect("the private address is reached");

	assert_eq!(address, ip("10.1.2.3"));
	assert_eq!(fake.lookups(), 0);
}

#[tokio::test]
async fn the_port_asked_for_is_the_port_connected_to() {
	let (_accepting, route) = listener().await;
	let fake = Fake::default().route("93.184.216.34:8080", route);

	let (_stream, address) = timeout(
		WAIT,
		reach(
			&fake,
			&quick(),
			&Host::Address(ip("93.184.216.34")),
			8080,
			false,
		),
	)
	.await
	.expect("reach answers within the test wait")
	.expect("the address is reached");

	assert_eq!(address, ip("93.184.216.34"));
	assert_eq!(fake.tried(), vec![sock("93.184.216.34:8080")]);
}

#[tokio::test]
async fn nothing_more_is_tried_once_an_address_accepts() {
	let (_accepting, route) = listener().await;
	let fake = Fake::default()
		.name("example.org", &["93.184.216.34", "93.184.216.35"])
		.route("93.184.216.34:443", route)
		.route("93.184.216.35:443", route);

	let (_stream, address) = attempt(&fake, host_name("example.org"), false)
		.await
		.expect("the first address is reached");

	assert_eq!(address, ip("93.184.216.34"));
	assert_eq!(fake.tried(), vec![sock("93.184.216.34:443")]);
}

#[tokio::test]
async fn a_name_with_only_an_ipv6_address_is_reached() {
	let (_accepting, route) = listener().await;
	let fake = Fake::default()
		.name("v6.example", &["2606:4700:4700::1111"])
		.route("[2606:4700:4700::1111]:443", route);

	let (_stream, address) = attempt(&fake, host_name("v6.example"), false)
		.await
		.expect("the IPv6 address is reached");

	assert_eq!(address, ip("2606:4700:4700::1111"));
}

#[tokio::test]
async fn a_mapped_private_literal_is_refused() {
	let fake = Fake::default();

	let err = attempt(&fake, Host::Address(ip("::ffff:10.1.2.3")), false)
		.await
		.expect_err("the mapped private address is refused");

	assert_eq!(err, Unreached::Address(Refused::Private));
	assert!(fake.tried().is_empty());
}

#[test]
fn every_refusal_has_its_word_and_is_a_403() {
	let refusals = [
		Refused::Unspecified,
		Refused::Loopback,
		Refused::Private,
		Refused::Shared,
		Refused::LinkLocal,
		Refused::Multicast,
		Refused::Reserved,
		Refused::Translated,
	];
	for refusal in refusals {
		let reason = Unreached::Address(refusal);
		assert_eq!(reason.reason(), refusal.as_str());
		assert_eq!(reason.status(), 403);
		assert!(reason.denied());
	}
}

#[tokio::test]
async fn the_second_address_is_reached_without_a_lookup_when_only_it_accepts() {
	let (listener, accepting) = crate::serve::testkit::listener().await;
	let accept = tokio::spawn(async move { listener.accept().await.is_ok() });
	let fake = crate::serve::testkit::Fake::default().route("93.184.216.35:443", accepting);
	let (_stream, address) = reach_addresses(
		&fake,
		&crate::serve::testkit::quick(),
		&[
			"93.184.216.34".parse().unwrap(),
			"93.184.216.35".parse().unwrap(),
		],
		443,
		false,
	)
	.await
	.expect("the second address accepts");
	assert_eq!(
		address,
		"93.184.216.35".parse::<std::net::IpAddr>().unwrap()
	);
	assert_eq!(fake.lookups(), 0);
	assert!(accept.await.expect("the accept task ends"));
}

#[tokio::test]
async fn an_empty_address_list_is_no_address_and_nothing_is_dialled() {
	let fake = crate::serve::testkit::Fake::default();
	let err = reach_addresses(&fake, &crate::serve::testkit::quick(), &[], 443, false)
		.await
		.expect_err("no address to reach");
	assert!(matches!(err, Unreached::NoAddress), "{err:?}");
	assert!(fake.tried().is_empty());
}

#[tokio::test]
async fn a_private_address_is_refused_without_a_connect_when_private_is_not_allowed() {
	let fake = crate::serve::testkit::Fake::default();
	let err = reach_addresses(
		&fake,
		&crate::serve::testkit::quick(),
		&["10.1.2.3".parse().unwrap()],
		443,
		false,
	)
	.await
	.expect_err("a private address is refused");
	assert!(
		matches!(err, Unreached::Address(crate::address::Refused::Private)),
		"{err:?}"
	);
	assert!(fake.tried().is_empty());
}
