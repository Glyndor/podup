use super::tests::{is_bound, no_claims, on_free_port, parsed, refused_pick, Attempt};
use super::*;

/// A range skips the host port that another entry of its own service names,
/// even when that entry comes after the range in the list.
#[tokio::test]
async fn a_range_skips_the_port_an_entry_of_its_service_names() {
	on_free_port(|first| async move {
		let Ok(_held) = tokio::net::TcpListener::bind(("127.0.0.1", first)).await else {
			return Attempt::TakenMeanwhile;
		};
		let mut ports = parsed(&format!("127.0.0.1:{first}-{}:80", first + 2));
		ports.extend(parsed(&format!("127.0.0.1:{}:443", first + 1)));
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
				return refused_pick(error, first..=first + 2, &[first + 2], 1).await;
			}
		};
		if chosen.len() == 2
			&& chosen[0].host_port == Some(first + 2)
			&& chosen[1].host_port == Some(first + 1)
		{
			return Attempt::Held;
		}
		if is_bound(first + 1).await || is_bound(first + 2).await {
			return Attempt::TakenMeanwhile;
		}
		Attempt::Wrong(format!("{chosen:?}"))
	})
	.await;
}

/// A range with no host address skips a port that the loopback address holds.
/// Linux refuses the wildcard in that case too, so this runs on every platform
/// and does not by itself show the wildcard-only probe was wrong.
#[tokio::test]
async fn a_range_without_host_address_is_probed_on_the_wildcard() {
	on_free_port(|first| async move {
		let Ok(_held) = tokio::net::TcpListener::bind(("127.0.0.1", first)).await else {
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
		if chosen[0].host_ip.is_empty() && chosen[0].host_port == Some(first + 1) {
			return Attempt::Held;
		}
		Attempt::Wrong(format!("{chosen:?}"))
	})
	.await;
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
