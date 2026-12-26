use super::*;
use crate::compose::types::PortMapping;
use crate::error::ComposeError;

/// A loopback port held by a listener for as long as the listener lives.
pub(super) async fn held_port() -> (tokio::net::TcpListener, u16) {
	let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
	let port = listener.local_addr().unwrap().port();
	(listener, port)
}

/// A loopback port that nothing holds at the time of the call.
pub(in crate::backends::engine::workload::container) async fn free_port() -> u16 {
	let (listener, port) = held_port().await;
	drop(listener);
	port
}

/// Whether `port` on the loopback address is bound by someone right now.
pub(in crate::backends::engine::workload::container) async fn is_bound(port: u16) -> bool {
	tokio::net::TcpListener::bind(("127.0.0.1", port))
		.await
		.is_err()
}

/// A create that failed with `error` while `needed` of the `eligible` ports were
/// expected to be free. Only the exhaustion error of `range` may be retried: it is
/// taken meanwhile when fewer of `eligible` are free now, a wrong answer while
/// enough are free. Any other error is a wrong answer at once.
pub(in crate::backends::engine::workload::container) async fn refused_pick(
	error: ComposeError,
	range: std::ops::RangeInclusive<u16>,
	eligible: &[u16],
	needed: usize,
) -> Attempt {
	let exhausted = ["80/tcp", "443/tcp"].iter().any(|port| {
		matches!(&error, ComposeError::InvalidPort(message)
			if *message == format!("no free host port in {}-{} for container port {port}", range.start(), range.end()))
	});
	if !exhausted {
		return Attempt::Wrong(format!("unexpected create failure: {error}"));
	}
	let mut free = 0;
	for port in eligible {
		free += usize::from(!is_bound(*port).await);
	}
	if free < needed {
		return Attempt::TakenMeanwhile;
	}
	Attempt::Wrong(format!(
		"the pick of {needed} of {range:?} was refused with {free} free of {eligible:?}"
	))
}

/// What one attempt of [`on_free_port`] found.
pub(in crate::backends::engine::workload::container) enum Attempt {
	/// The assertions hold.
	Held,
	/// A port the attempt needed was bound by another test of the run between the
	/// pick of the port and the probe, so the attempt is repeated on a fresh port.
	TakenMeanwhile,
	/// The code did something wrong: the run is reported at once.
	Wrong(String),
}

/// Runs `attempt` on a port that was free a moment ago, up to three times. The
/// attempt says whether a port it needed was taken meanwhile; any other failure
/// ends the test at once.
pub(in crate::backends::engine::workload::container) async fn on_free_port<F, Fut>(mut attempt: F)
where
	F: FnMut(u16) -> Fut,
	Fut: std::future::Future<Output = Attempt>,
{
	for _ in 0..3 {
		let port = free_port().await;
		match attempt(port).await {
			Attempt::Held => return,
			Attempt::TakenMeanwhile => {}
			Attempt::Wrong(reason) => panic!("{reason}"),
		}
	}
	panic!("a port needed by the test was taken by another test in every attempt");
}

pub(super) fn parsed(spec: &str) -> Vec<ParsedPort> {
	crate::ports::parse_ports(&[PortMapping::Short(spec.to_string())]).unwrap()
}

pub(super) fn binding(
	host_port: u16,
	container_port: u16,
	protocol: &str,
	running: bool,
) -> Binding {
	Binding {
		host_port,
		container_port,
		protocol: protocol.to_string(),
		host_ip: "127.0.0.1".to_string(),
		running,
	}
}

/// The claim table of an engine that has created no container yet.
pub(super) fn no_claims() -> HostPortClaims {
	std::sync::Mutex::new(std::collections::HashMap::new())
}

#[tokio::test]
async fn a_range_publishes_one_free_port_of_it() {
	// The first port of the range is held, so the pick is one of the next two.
	let (_held, first) = held_port().await;
	let last = first + 2;
	let ports = parsed(&format!("127.0.0.1:{first}-{last}:80"));
	assert_eq!(ports.len(), 3);
	let chosen = choose_range_ports(
		&no_claims(),
		"proj-web-1",
		ports,
		&[],
		&std::collections::HashSet::new(),
	)
	.await
	.unwrap();
	assert_eq!(chosen.len(), 1, "{chosen:?}");
	let port = chosen[0].host_port.expect("a host port");
	assert!(
		port != first && (first + 1..=last).contains(&port),
		"{port}"
	);
	assert!(chosen[0].host_range.is_none());
	assert_eq!(chosen[0].container_port, 80);
}

#[tokio::test]
async fn the_lowest_free_port_is_picked_when_nothing_was_published_before() {
	on_free_port(|first| async move {
		let ports = parsed(&format!("127.0.0.1:{first}-{}:80", first + 2));
		let chosen = choose_range_ports(
			&no_claims(),
			"proj-web-1",
			ports,
			&[],
			&std::collections::HashSet::new(),
		)
		.await
		.unwrap();
		if chosen[0].host_port == Some(first) {
			return Attempt::Held;
		}
		if is_bound(first).await {
			return Attempt::TakenMeanwhile;
		}
		Attempt::Wrong(format!("{chosen:?}"))
	})
	.await;
}

#[tokio::test]
async fn the_port_the_replaced_container_publishes_is_kept_while_free() {
	// The replaced container is running, so its port is returned without a probe:
	// no port of the range has to be free for this test.
	let first = free_port().await;
	let last = first + 2;
	let ports = parsed(&format!("127.0.0.1:{first}-{last}:80"));
	let previous = [binding(last, 80, "tcp", true)];
	let chosen = choose_range_ports(
		&no_claims(),
		"proj-web-1",
		ports,
		&previous,
		&std::collections::HashSet::new(),
	)
	.await
	.unwrap();
	assert_eq!(chosen[0].host_port, Some(last));
}

#[tokio::test]
async fn a_previous_port_for_another_container_port_is_not_kept() {
	on_free_port(|first| async move {
		let ports = parsed(&format!("127.0.0.1:{first}-{}:80", first + 2));
		let previous = [binding(first + 1, 443, "tcp", true)];
		let chosen = choose_range_ports(
			&no_claims(),
			"proj-web-1",
			ports,
			&previous,
			&std::collections::HashSet::new(),
		)
		.await
		.unwrap();
		if chosen[0].host_port == Some(first) {
			return Attempt::Held;
		}
		if is_bound(first).await {
			return Attempt::TakenMeanwhile;
		}
		Attempt::Wrong(format!("{chosen:?}"))
	})
	.await;
}

#[tokio::test]
async fn a_stopped_previous_container_does_not_keep_a_busy_port() {
	on_free_port(|first| async move {
		// The stopped container holds no port, so its configured port is probed,
		// and the lowest free port of the range is taken instead.
		let last = first + 2;
		let _busy = tokio::net::TcpListener::bind(("127.0.0.1", last))
			.await
			.expect("the port is free for the test");
		let ports = parsed(&format!("127.0.0.1:{first}-{last}:80"));
		let previous = [binding(last, 80, "tcp", false)];
		let chosen = choose_range_ports(
			&no_claims(),
			"proj-web-1",
			ports,
			&previous,
			&std::collections::HashSet::new(),
		)
		.await
		.unwrap();
		if chosen[0].host_port == Some(first) {
			return Attempt::Held;
		}
		if is_bound(first).await {
			return Attempt::TakenMeanwhile;
		}
		Attempt::Wrong(format!("{chosen:?}"))
	})
	.await;
}

#[tokio::test]
async fn a_running_previous_container_keeps_its_port_without_a_probe() {
	// The running container is removed before the new one starts, so its port
	// is taken as it is, even though the listener here holds it.
	let first = free_port().await;
	let last = first + 2;
	let _busy = tokio::net::TcpListener::bind(("127.0.0.1", last))
		.await
		.expect("the port is free for the test");
	let ports = parsed(&format!("127.0.0.1:{first}-{last}:80"));
	let previous = [binding(last, 80, "tcp", true)];
	let chosen = choose_range_ports(
		&no_claims(),
		"proj-web-1",
		ports,
		&previous,
		&std::collections::HashSet::new(),
	)
	.await
	.unwrap();
	assert_eq!(chosen[0].host_port, Some(last));
}

#[tokio::test]
async fn two_ranges_of_one_container_do_not_share_a_host_port() {
	// Two ports of the range must be free: another test of this run may take some.
	on_free_port(|first| async move {
		let last = first + 2;
		let mut ports = parsed(&format!("127.0.0.1:{first}-{last}:80"));
		ports.extend(parsed(&format!("127.0.0.1:{first}-{last}:443")));
		let claims = no_claims();
		let none = std::collections::HashSet::new();
		let chosen = match choose_range_ports(&claims, "proj-web-1", ports, &[], &none).await {
			Ok(chosen) => chosen,
			Err(error) => {
				return refused_pick(error, first..=last, &[first, first + 1, last], 2).await;
			}
		};
		assert_eq!(chosen.len(), 2, "{chosen:?}");
		assert_ne!(chosen[0].host_port, chosen[1].host_port);
		Attempt::Held
	})
	.await;
}

#[tokio::test]
async fn two_containers_of_one_run_do_not_share_a_free_port() {
	on_free_port(|first| async move {
		// Neither container has bound its port yet, so the first pick is free on
		// the probe, and the second create of the run must not take it.
		let last = first + 2;
		let claims = no_claims();
		let web = parsed(&format!("127.0.0.1:{first}-{last}:80"));
		let api = parsed(&format!("127.0.0.1:{first}-{last}:3000"));
		let none = std::collections::HashSet::new();
		let web = choose_range_ports(&claims, "proj-web-1", web, &[], &none)
			.await
			.unwrap();
		let none = std::collections::HashSet::new();
		let api = choose_range_ports(&claims, "proj-api-1", api, &[], &none)
			.await
			.unwrap();
		let api_port = api[0].host_port.expect("a host port");
		if web[0].host_port == Some(first)
			&& api_port != first
			&& (first + 1..=last).contains(&api_port)
		{
			return Attempt::Held;
		}
		if is_bound(first).await {
			return Attempt::TakenMeanwhile;
		}
		Attempt::Wrong(format!("web {web:?}, api {api:?}"))
	})
	.await;
}

#[tokio::test]
async fn a_claim_is_given_back_with_its_container() {
	on_free_port(|first| async move {
		let claims = no_claims();
		let web = parsed(&format!("127.0.0.1:{first}-{}:80", first + 2));
		let none = std::collections::HashSet::new();
		let web = choose_range_ports(&claims, "proj-web-1", web, &[], &none)
			.await
			.unwrap();
		release_claims(&claims, "proj-web-1");
		let api = parsed(&format!("127.0.0.1:{first}-{}:3000", first + 2));
		let none = std::collections::HashSet::new();
		let api = choose_range_ports(&claims, "proj-api-1", api, &[], &none)
			.await
			.unwrap();
		if web[0].host_port == Some(first) && api[0].host_port == Some(first) {
			return Attempt::Held;
		}
		if is_bound(first).await {
			return Attempt::TakenMeanwhile;
		}
		Attempt::Wrong(format!("web {web:?}, api {api:?}"))
	})
	.await;
}

#[tokio::test]
async fn a_range_with_no_free_port_is_refused() {
	let (_first_held, first) = held_port().await;
	let _second_held = tokio::net::TcpListener::bind(("127.0.0.1", first + 1))
		.await
		.expect("the next port is free for the test");
	let ports = parsed(&format!("127.0.0.1:{first}-{}:80", first + 1));
	let err = choose_range_ports(
		&no_claims(),
		"proj-web-1",
		ports,
		&[],
		&std::collections::HashSet::new(),
	)
	.await
	.expect_err("both ports are taken");
	assert!(err.to_string().contains("no free host port"), "{err}");
}

#[tokio::test]
async fn a_bind_error_other_than_a_busy_port_is_returned_with_its_text() {
	// 192.0.2.1 is a documentation address that this host does not carry, so
	// the bind fails for a reason other than a busy port.
	let ports = parsed("192.0.2.1:8000-8002:80");
	let err = choose_range_ports(
		&no_claims(),
		"proj-web-1",
		ports,
		&[],
		&std::collections::HashSet::new(),
	)
	.await
	.expect_err("the address is not on this host");
	let text = err.to_string();
	assert!(text.contains("cannot bind 192.0.2.1:"), "{text}");
	assert!(!text.contains("no free host port"), "{text}");
}

#[tokio::test]
async fn an_entry_without_a_range_passes_through_as_it_is() {
	let ports = parsed("8080:80");
	let chosen = choose_range_ports(
		&no_claims(),
		"proj-web-1",
		ports,
		&[],
		&std::collections::HashSet::new(),
	)
	.await
	.unwrap();
	assert_eq!(chosen.len(), 1);
	assert_eq!(chosen[0].host_port, Some(8080));
	assert_eq!(chosen[0].container_port, 80);
}

/// A port one service names is claimed too, so the range of another service of
/// the same run does not take it.
#[tokio::test]
async fn a_named_port_is_not_taken_by_the_range_of_another_service() {
	// The range needs one of the two ports after the named one to be free: another
	// test of this run may take them meanwhile.
	on_free_port(|first| async move {
		let claims = no_claims();
		let web = parsed(&format!("127.0.0.1:{first}:80"));
		let none = std::collections::HashSet::new();
		let web = choose_range_ports(&claims, "proj-web-1", web, &[], &none)
			.await
			.unwrap();
		assert_eq!(web[0].host_port, Some(first));
		let api = parsed(&format!("127.0.0.1:{first}-{}:80", first + 2));
		let api = match choose_range_ports(&claims, "proj-api-1", api, &[], &none).await {
			Ok(api) => api,
			Err(error) => {
				return refused_pick(error, first..=first + 2, &[first + 1, first + 2], 1).await;
			}
		};
		assert_ne!(
			api[0].host_port, web[0].host_port,
			"the range took the port the other service names"
		);
		assert!((first + 1..=first + 2).contains(&api[0].host_port.expect("a host port")));
		Attempt::Held
	})
	.await;
}

/// A range skips the host port that another entry of its own service names,
/// even when that entry comes after the range in the list.
#[tokio::test]
async fn a_range_skips_the_port_an_entry_of_its_service_names() {
	let (_held, first) = held_port().await;
	let mut ports = parsed(&format!("127.0.0.1:{first}-{}:80", first + 2));
	ports.extend(parsed(&format!("127.0.0.1:{}:443", first + 1)));
	let chosen = choose_range_ports(
		&no_claims(),
		"proj-web-1",
		ports,
		&[],
		&std::collections::HashSet::new(),
	)
	.await
	.unwrap();
	assert_eq!(chosen.len(), 2, "{chosen:?}");
	assert_eq!(chosen[0].host_port, Some(first + 2));
	assert_eq!(chosen[1].host_port, Some(first + 1));
}

/// A port the replaced container published on another address is probed
/// there, not kept, so a port busy on the entry's address is skipped.
#[tokio::test]
async fn a_port_kept_on_another_address_is_probed() {
	on_free_port(|first| async move {
		let last = first + 2;
		// `last` is bound on every interface, so the probe on the wildcard finds it taken.
		let _busy = tokio::net::TcpListener::bind(("0.0.0.0", last))
			.await
			.expect("the port is free for the test");
		let ports = parsed(&format!("0.0.0.0:{first}-{last}:80"));
		let previous = [Binding {
			host_port: last,
			container_port: 80,
			protocol: "tcp".to_string(),
			host_ip: "127.0.0.1".to_string(),
			running: true,
		}];
		let chosen = choose_range_ports(
			&no_claims(),
			"proj-web-1",
			ports,
			&previous,
			&std::collections::HashSet::new(),
		)
		.await
		.unwrap();
		if chosen[0].host_port == Some(first) {
			return Attempt::Held;
		}
		if is_bound(first).await {
			return Attempt::TakenMeanwhile;
		}
		Attempt::Wrong(format!("{chosen:?}"))
	})
	.await;
}

/// A UDP range probes UDP ports: a UDP port bound on the address is skipped.
#[tokio::test]
async fn a_udp_range_skips_a_busy_udp_port() {
	let busy = tokio::net::UdpSocket::bind(("127.0.0.1", 0))
		.await
		.expect("a loopback UDP port");
	let first = busy.local_addr().unwrap().port();
	let ports = parsed(&format!("127.0.0.1:{first}-{}:80/udp", first + 1));
	let chosen = choose_range_ports(
		&no_claims(),
		"proj-web-1",
		ports,
		&[],
		&std::collections::HashSet::new(),
	)
	.await
	.unwrap();
	assert_eq!(chosen[0].host_port, Some(first + 1));
	assert_eq!(chosen[0].protocol, "udp");
}

/// The addresses an entry without host address is probed on: the wildcard and
/// the loopback address; an entry with an address is probed on that one alone.
#[test]
fn an_entry_without_host_address_is_probed_on_the_wildcard_and_the_loopback() {
	assert_eq!(
		probe_addresses("").unwrap(),
		vec![
			IpAddr::V4(Ipv4Addr::UNSPECIFIED),
			IpAddr::V4(Ipv4Addr::LOCALHOST)
		]
	);
	assert_eq!(
		probe_addresses("192.0.2.1").unwrap(),
		vec![IpAddr::V4(Ipv4Addr::new(192, 0, 2, 1))]
	);
}

/// A range with no host address skips a port that the loopback address holds.
/// Linux refuses the wildcard in that case too, so this runs on every platform
/// and does not by itself show the wildcard-only probe was wrong.
#[tokio::test]
async fn a_range_without_host_address_is_probed_on_the_wildcard() {
	let (_held, first) = held_port().await;
	let ports = parsed(&format!("{first}-{}:80", first + 1));
	let chosen = choose_range_ports(
		&no_claims(),
		"proj-web-1",
		ports,
		&[],
		&std::collections::HashSet::new(),
	)
	.await
	.unwrap();
	assert_eq!(chosen[0].host_ip, "");
	assert_eq!(chosen[0].host_port, Some(first + 1));
}

/// Two range picks awaited together get different ports, because each claims
/// its candidate before it probes.
#[tokio::test]
async fn two_range_picks_awaited_together_get_different_ports() {
	// Both picks need one of the two ports of the range: another test of this run
	// may take them meanwhile.
	on_free_port(|first| async move {
		let claims = no_claims();
		let none = std::collections::HashSet::new();
		let web = parsed(&format!("127.0.0.1:{first}-{}:80", first + 1));
		let api = parsed(&format!("127.0.0.1:{first}-{}:3000", first + 1));
		let web = choose_range_ports(&claims, "proj-web-1", web, &[], &none);
		let api = choose_range_ports(&claims, "proj-api-1", api, &[], &none);
		let (web, api) = tokio::join!(web, api);
		let (web, api) = match (web, api) {
			(Ok(web), Ok(api)) => (web, api),
			(Err(error), _) | (_, Err(error)) => {
				return refused_pick(error, first..=first + 1, &[first, first + 1], 2).await;
			}
		};
		assert_ne!(web[0].host_port, api[0].host_port, "{web:?} {api:?}");
		Attempt::Held
	})
	.await;
}
