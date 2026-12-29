use super::tests::{binding, is_bound, no_claims, on_free_port, parsed, refused_pick, Attempt};
use super::*;

/// A container that was created and never started keeps its claim: nothing binds
/// its port yet, so the next create of the run must not take it.
#[tokio::test]
async fn a_container_that_was_not_started_keeps_its_claim() {
	on_free_port(|first| async move {
		let Ok(_held) = tokio::net::TcpListener::bind(("127.0.0.1", first)).await else {
			return Attempt::TakenMeanwhile;
		};
		let claims = no_claims();
		let web = parsed(&format!("127.0.0.1:{first}-{}:80", first + 2));
		let web = match choose_range_ports(
			&claims,
			"proj-web-1",
			web,
			&[],
			&std::collections::HashSet::new(),
		)
		.await
		{
			Ok(web) => web,
			Err(error) => {
				return refused_pick(error, first..=first + 2, &[first + 1, first + 2], 1).await;
			}
		};
		// No release: the container was created, not started.
		let api = parsed(&format!("127.0.0.1:{first}-{}:3000", first + 2));
		let api = match choose_range_ports(
			&claims,
			"proj-api-1",
			api,
			&[],
			&std::collections::HashSet::new(),
		)
		.await
		{
			Ok(api) => api,
			Err(error) => {
				return refused_pick(error, first..=first + 2, &[first + 1, first + 2], 1).await;
			}
		};
		assert_ne!(api[0].host_port, web[0].host_port, "{api:?}");
		assert!((first + 1..=first + 2).contains(&api[0].host_port.expect("a host port")));
		Attempt::Held
	})
	.await;
}

/// The range of one service is picked before another service names a port of
/// that range: the range skips the named port, so the two never share it.
#[tokio::test]
async fn a_range_picked_first_skips_a_port_another_service_names() {
	on_free_port(|first| async move {
		let Ok(_held) = tokio::net::TcpListener::bind(("127.0.0.1", first)).await else {
			return Attempt::TakenMeanwhile;
		};
		let claims = no_claims();
		let named: std::collections::HashSet<(String, u16)> =
			[("tcp".to_string(), first + 1)].into_iter().collect();
		let api = parsed(&format!("127.0.0.1:{first}-{}:3000", first + 2));
		let api = match choose_range_ports(&claims, "proj-api-1", api, &[], &named).await {
			Ok(api) => api,
			Err(error) => return refused_pick(error, first..=first + 2, &[first + 2], 1).await,
		};
		let web = parsed(&format!("127.0.0.1:{}:80", first + 1));
		let web = match choose_range_ports(&claims, "proj-web-1", web, &[], &named).await {
			Ok(web) => web,
			Err(error) => return Attempt::Wrong(format!("web: {error}")),
		};
		if api[0].host_port == Some(first + 2) && web[0].host_port == Some(first + 1) {
			return Attempt::Held;
		}
		if is_bound(first + 1).await || is_bound(first + 2).await {
			return Attempt::TakenMeanwhile;
		}
		Attempt::Wrong(format!("{api:?} {web:?}"))
	})
	.await;
}

/// Two services may name one host port on different addresses: the second claim
/// is not an error here, the engine decides at the start.
#[tokio::test]
async fn a_named_port_claimed_on_another_address_is_not_an_error() {
	let claims = no_claims();
	let web = parsed("127.0.0.1:8000:80");
	choose_range_ports(
		&claims,
		"proj-web-1",
		web,
		&[],
		&std::collections::HashSet::new(),
	)
	.await
	.expect("the first service names the port");
	let api = parsed("192.0.2.1:8000:3000");
	let api = choose_range_ports(
		&claims,
		"proj-api-1",
		api,
		&[],
		&std::collections::HashSet::new(),
	)
	.await
	.expect("a named port held on another address is not refused here");
	assert_eq!(api[0].host_port, Some(8000));
}

/// The port the replaced container publishes is not kept when another service of
/// the project names it. The ports are taken from a free one, and a run where
/// another test takes one of them again is retried, as the neighbours do.
#[tokio::test]
async fn a_replaced_port_another_service_now_names_is_not_kept() {
	on_free_port(|first| async move {
		let Ok(_held) = tokio::net::TcpListener::bind(("127.0.0.1", first)).await else {
			return Attempt::TakenMeanwhile;
		};
		let last = first + 2;
		let named: std::collections::HashSet<(String, u16)> =
			[("tcp".to_string(), last)].into_iter().collect();
		let ports = parsed(&format!("127.0.0.1:{first}-{last}:80"));
		let previous = [binding(last, 80, "tcp", true)];
		let Ok(chosen) =
			choose_range_ports(&no_claims(), "proj-web-1", ports, &previous, &named).await
		else {
			return Attempt::TakenMeanwhile;
		};
		if chosen[0].host_port == Some(first + 1) {
			Attempt::Held
		} else {
			Attempt::Wrong(format!("{chosen:?}"))
		}
	})
	.await;
}

/// A replaced port that was reported only on the IPv6 wildcard `::` is kept: the
/// wildcard spellings name the same address, as `0.0.0.0` does.
#[tokio::test]
async fn a_replaced_port_reported_only_on_the_ipv6_wildcard_is_kept() {
	on_free_port(|first| async move {
		let last = first + 1;
		let previous = [Binding {
			host_port: last,
			container_port: 80,
			protocol: "tcp".to_string(),
			host_ip: "::".to_string(),
			running: true,
		}];
		let ports = parsed(&format!("{first}-{last}:80"));
		let Ok(chosen) = choose_range_ports(
			&no_claims(),
			"proj-web-1",
			ports,
			&previous,
			&std::collections::HashSet::new(),
		)
		.await
		else {
			return Attempt::TakenMeanwhile;
		};
		if chosen[0].host_port == Some(last) {
			Attempt::Held
		} else {
			Attempt::Wrong(format!("{chosen:?}"))
		}
	})
	.await;
}

/// Whether this process may bind a privileged port. The refusal tests need it
/// not to, and return at once when it can.
async fn may_bind_privileged_port() -> bool {
	tokio::net::TcpListener::bind(("127.0.0.1", 1))
		.await
		.is_ok()
}

/// In a range, a privileged port this user may not bind is skipped like a busy
/// one, and the next free port of the range is taken.
#[tokio::test]
async fn a_privileged_candidate_refused_by_permission_is_skipped() {
	if may_bind_privileged_port().await {
		return;
	}
	let ports = parsed("127.0.0.1:1-1024:80");
	let chosen = choose_range_ports(
		&no_claims(),
		"proj-web-1",
		ports,
		&[],
		&std::collections::HashSet::new(),
	)
	.await
	.expect("the refused candidates are skipped, not an error");
	let port = chosen[0].host_port.expect("a host port");
	assert!(port >= 1024, "{port}");
}

/// When every candidate of a range is refused, the error says the permission was
/// refused and names the ports.
#[tokio::test]
async fn a_range_refused_by_permission_names_the_refused_ports() {
	if may_bind_privileged_port().await {
		return;
	}
	let ports = parsed("127.0.0.1:1-3:80");
	let err = choose_range_ports(
		&no_claims(),
		"proj-web-1",
		ports,
		&[],
		&std::collections::HashSet::new(),
	)
	.await
	.expect_err("no port of 1-3 may be bound without privileges");
	let text = err.to_string();
	assert!(text.contains("no free host port in 1-3"), "{text}");
	assert!(text.contains("permission denied binding 1, 2, 3"), "{text}");
}

/// A running container that publishes 8002 on the wildcard address, reported by
/// the engine as `0.0.0.0` and as `::`, keeps 8002 when its replacement names the
/// range without an address: no probe is needed for a port it runs on.
#[tokio::test]
async fn a_replaced_port_reported_on_every_wildcard_spelling_is_kept() {
	let previous = [
		Binding {
			host_port: 8002,
			container_port: 80,
			protocol: "tcp".to_string(),
			host_ip: "0.0.0.0".to_string(),
			running: true,
		},
		Binding {
			host_port: 8002,
			container_port: 80,
			protocol: "tcp".to_string(),
			host_ip: "::".to_string(),
			running: true,
		},
	];
	let ports = parsed("8000-8002:80");
	let chosen = choose_range_ports(
		&no_claims(),
		"proj-web-1",
		ports,
		&previous,
		&std::collections::HashSet::new(),
	)
	.await
	.unwrap();
	assert_eq!(chosen[0].host_port, Some(8002), "{chosen:?}");
}

/// A range with no host address is not given a port that a socket holds on the IPv6
/// loopback only. The IPv4 wildcard is free, but the IPv6 wildcard would be taken.
#[tokio::test]
async fn a_range_without_host_address_skips_a_port_held_on_ipv6() {
	if tokio::net::TcpListener::bind("[::1]:0").await.is_err() {
		// No IPv6 loopback on this machine, so no IPv6 port can be held for the test.
		return;
	}
	on_free_port(|first| async move {
		let Ok(_held) = tokio::net::TcpListener::bind(("::1", first)).await else {
			return Attempt::TakenMeanwhile;
		};
		let ports = parsed(&format!("{first}-{}:80", first + 2));
		let chosen = choose_range_ports(
			&no_claims(),
			"proj-web-1",
			ports,
			&[],
			&std::collections::HashSet::new(),
		)
		.await
		.unwrap();
		if chosen[0]
			.host_port
			.is_some_and(|port| port != first && (first + 1..=first + 2).contains(&port))
		{
			return Attempt::Held;
		}
		Attempt::Wrong(format!("{chosen:?}"))
	})
	.await;
}
