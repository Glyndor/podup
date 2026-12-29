use super::tests::{is_bound, no_claims, on_free_port, parsed, refused_pick, Attempt};
use super::*;

fn v4(a: Ipv4Addr) -> IpAddr {
	IpAddr::V4(a)
}

fn v6(a: Ipv6Addr) -> IpAddr {
	IpAddr::V6(a)
}

#[test]
fn an_entry_without_address_is_probed_on_ipv4_when_there_is_no_ipv6() {
	assert_eq!(
		probe_addresses("", false).unwrap(),
		vec![v4(Ipv4Addr::UNSPECIFIED), v4(Ipv4Addr::LOCALHOST)]
	);
}

#[test]
fn an_entry_without_address_is_probed_on_ipv6_too_when_the_host_has_it() {
	assert_eq!(
		probe_addresses("", true).unwrap(),
		vec![
			v4(Ipv4Addr::UNSPECIFIED),
			v4(Ipv4Addr::LOCALHOST),
			v6(Ipv6Addr::UNSPECIFIED),
			v6(Ipv6Addr::LOCALHOST),
		]
	);
}

#[test]
fn a_written_ipv4_wildcard_is_probed_like_no_address() {
	for ipv6 in [false, true] {
		assert_eq!(
			probe_addresses("0.0.0.0", ipv6).unwrap(),
			probe_addresses("", ipv6).unwrap(),
			"ipv6={ipv6}"
		);
	}
}

#[test]
fn a_written_ipv6_wildcard_is_probed_like_no_address() {
	assert_eq!(
		probe_addresses("::", true).unwrap(),
		probe_addresses("", true).unwrap()
	);
}

#[test]
fn a_specific_ipv4_address_is_probed_alone() {
	for ipv6 in [false, true] {
		assert_eq!(
			probe_addresses("127.0.0.1", ipv6).unwrap(),
			vec![v4(Ipv4Addr::LOCALHOST)],
			"ipv6={ipv6}"
		);
	}
}

#[test]
fn the_ipv6_loopback_is_probed_alone() {
	for ipv6 in [false, true] {
		assert_eq!(
			probe_addresses("::1", ipv6).unwrap(),
			vec![v6(Ipv6Addr::LOCALHOST)],
			"ipv6={ipv6}"
		);
	}
}

#[test]
fn a_host_address_that_is_not_an_ip_is_refused() {
	assert!(probe_addresses("not-an-address", true).is_err());
}

/// A port held only on the IPv6 loopback is busy for a range without address,
/// so the range picks the next port. Before the IPv6 probe the held port was
/// chosen and `up` failed on it.
#[tokio::test]
async fn a_port_held_only_on_the_ipv6_loopback_is_not_chosen() {
	if !ipv6_available().await {
		eprintln!("skipped: this machine has no IPv6 loopback to hold a port on");
		return;
	}
	on_free_port(|first| async move {
		let Ok(_held) =
			tokio::net::TcpListener::bind(SocketAddr::new(v6(Ipv6Addr::LOCALHOST), first)).await
		else {
			return Attempt::TakenMeanwhile;
		};
		let ports = parsed(&format!("{first}-{}:80", first + 1));
		let chosen = match choose_range_ports(
			&no_claims(),
			"proj-web-1",
			ports,
			&[],
			&std::collections::HashSet::new(),
		)
		.await
		{
			Ok(chosen) => chosen,
			Err(error) => {
				return refused_pick(error, first..=first + 1, &[first + 1], 1).await;
			}
		};
		if chosen[0].host_port == Some(first + 1) {
			return Attempt::Held;
		}
		if is_bound(first + 1).await {
			return Attempt::TakenMeanwhile;
		}
		Attempt::Wrong(format!("{chosen:?}"))
	})
	.await;
}
