use std::time::Duration;

use super::*;
use crate::request::testkit::policy;

fn table(extra: &str) -> Clients {
	let policy = policy(extra);
	Clients::new(&policy.limits, policy.table_full)
}

fn ip(text: &str) -> IpAddr {
	text.parse().unwrap()
}

fn status(got: Result<ClientSeat, Refusal>) -> u16 {
	got.map_or_else(|refusal| refusal.status, |_| 200)
}

/// One connection of `client` at `now`: a seat, then the rate of its request.
fn admit(clients: &Clients, client: IpAddr, now: Instant) -> Result<ClientSeat, Refusal> {
	let seat = clients.take_seat(client, now)?;
	clients.charge_rate(client, now)?;
	Ok(seat)
}

#[test]
fn a_request_refused_by_rate_gives_its_seat_back() {
	let clients = table("limit client-connections 2\nlimit client-rate 1/m\n");
	let now = Instant::now();
	let _first = admit(&clients, ip("10.0.0.1"), now).expect("a seat and a rate");
	assert_eq!(status(admit(&clients, ip("10.0.0.1"), now)), 429);
	let _second = clients
		.take_seat(ip("10.0.0.1"), now)
		.expect("the refused request gave its seat back");
	let Err(refusal) = clients.take_seat(ip("10.0.0.1"), now) else {
		panic!("two seats are held");
	};
	assert_eq!(refusal.rule, "limit.client-connections");
	assert_eq!(refusal.status, 429);
}

#[test]
fn charging_a_client_without_an_entry_creates_none() {
	let clients = table("limit client-connections 2\nlimit client-rate 1/m\n");
	assert_eq!(clients.charge_rate(ip("10.0.0.1"), Instant::now()), Ok(()));
	assert_eq!(clients.len(), 0);
}

#[test]
fn a_connection_without_a_request_spends_no_rate() {
	let clients = table("limit client-connections 2\nlimit client-rate 1/m\n");
	let now = Instant::now();
	let _idle = clients.take_seat(ip("10.0.0.1"), now).expect("a seat");
	assert!(clients.charge_rate(ip("10.0.0.2"), now).is_ok());
	let _other = clients.take_seat(ip("10.0.0.2"), now).expect("a seat");
	assert!(clients.charge_rate(ip("10.0.0.2"), now).is_ok());
	assert_eq!(
		clients
			.charge_rate(ip("10.0.0.2"), now)
			.map_err(|r| r.status),
		Err(429)
	);
}

#[test]
fn a_seat_refused_for_want_of_connections_spends_no_rate() {
	let clients = table("limit client-connections 1\nlimit client-rate 1/m\n");
	let now = Instant::now();
	let held = clients.take_seat(ip("10.0.0.1"), now).expect("a seat");
	assert_eq!(status(admit(&clients, ip("10.0.0.1"), now)), 429);
	drop(held);
	assert_eq!(status(admit(&clients, ip("10.0.0.1"), now)), 200);
}

#[test]
fn connections_are_counted_per_client() {
	let clients = table("limit client-connections 1\n");
	let now = Instant::now();
	let first = admit(&clients, ip("10.0.0.1"), now);
	assert_eq!(status(admit(&clients, ip("::ffff:10.0.0.1"), now)), 429);
	assert_eq!(status(admit(&clients, ip("10.0.0.2"), now)), 200);
	drop(first);
	assert_eq!(status(admit(&clients, ip("10.0.0.1"), now)), 200);
}

#[test]
fn a_rate_is_kept_after_the_request_ends() {
	let clients = table("limit client-rate 1/m\n");
	let start = Instant::now();
	assert_eq!(status(admit(&clients, ip("10.0.0.1"), start)), 200);
	let early = start + Duration::from_secs(59);
	assert_eq!(status(admit(&clients, ip("10.0.0.1"), early)), 429);
	let due = start + Duration::from_secs(60);
	assert_eq!(status(admit(&clients, ip("10.0.0.1"), due)), 200);
}

#[test]
fn one_v6_prefix_is_one_client() {
	let clients = table("limit client-rate 1/h\n");
	let now = Instant::now();
	assert_eq!(status(admit(&clients, ip("2001:db8:0:1::1"), now)), 200);
	assert_eq!(
		status(admit(&clients, ip("2001:db8:0:1:ffff::2"), now)),
		429
	);
	assert_eq!(status(admit(&clients, ip("2001:db8:0:2::1"), now)), 200);
	assert_eq!(clients.len(), 2);
}

#[test]
fn a_table_of_busy_entries_evicts_none() {
	let limits = "limit client-connections 1\nlimit client-table 16\n";
	let start = Instant::now();
	let later = start + Duration::from_secs(86_400);
	let fill = |clients: &Clients| -> Vec<_> {
		(1..=16)
			.map(|n| admit(clients, ip(&format!("10.0.0.{n}")), start).unwrap())
			.collect()
	};
	let refusing = table(limits);
	let mut seats = fill(&refusing);
	let got = admit(&refusing, ip("10.0.1.1"), later).map(|_| ());
	assert_eq!(got, Err(Refusal::new("limit.client-table", 503)));
	drop(seats.pop());
	assert_eq!(status(admit(&refusing, ip("10.0.1.1"), later)), 200);
	let allowing = table(&format!("{limits}client-table-full allow\n"));
	let _seats = fill(&allowing);
	assert_eq!(status(admit(&allowing, ip("10.0.1.1"), later)), 200);
	assert_eq!(allowing.len(), 16);
}

#[test]
fn a_full_table_evicts_only_what_holds_nothing() {
	let extra = "limit client-rate 1/m\nlimit client-table 16\n";
	let start = Instant::now();
	let fill = |clients: &Clients| {
		for n in 1..=16 {
			let at = start + Duration::from_secs(n);
			assert_eq!(status(admit(clients, ip(&format!("10.0.0.{n}")), at)), 200);
		}
	};
	let refusing = table(extra);
	fill(&refusing);
	let soon = start + Duration::from_secs(30);
	let got = admit(&refusing, ip("10.0.1.1"), soon).map(|_| ());
	assert_eq!(got, Err(Refusal::new("limit.client-table", 503)));
	let later = start + Duration::from_secs(61);
	assert_eq!(status(admit(&refusing, ip("10.0.1.1"), later)), 200);
	assert_eq!(refusing.len(), 16);
	assert_eq!(status(admit(&refusing, ip("10.0.0.2"), later)), 429);

	let allowing = table(&format!("{extra}client-table-full allow\n"));
	fill(&allowing);
	assert_eq!(status(admit(&allowing, ip("10.0.1.1"), soon)), 200);
	assert_eq!(allowing.len(), 16);
}

#[test]
fn without_a_client_limit_nothing_is_kept() {
	let clients = table("");
	let now = Instant::now();
	for n in 0..1000u32 {
		assert_eq!(status(admit(&clients, IpAddr::V4(n.into()), now)), 200);
	}
	assert!(clients.is_empty());
}

#[test]
fn a_full_v6_address_is_its_own_client_at_prefix_128() {
	let clients = table("limit client-rate 1/h\nlimit client-v6-prefix 128\n");
	let now = Instant::now();
	assert!(admit(&clients, ip("2001:db8::1"), now).is_ok());
	assert!(admit(&clients, ip("2001:db8::2"), now).is_ok());
	assert!(admit(&clients, ip("2001:db8::1"), now).is_err());
}

#[test]
fn two_tasks_admitting_one_client_at_once_hold_one_seat() {
	let clients = table("limit client-connections 1\n");
	let now = Instant::now();
	let results: Vec<_> = std::thread::scope(|scope| {
		let handles: Vec<_> = (0..8)
			.map(|_| scope.spawn(|| admit(&clients, ip("10.0.0.1"), now)))
			.collect();
		handles
			.into_iter()
			.map(|h| h.join().expect("a task"))
			.collect()
	});
	assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
}

#[test]
fn sixteen_threads_taking_and_releasing_one_seat_leave_it_free() {
	let clients = table("limit client-connections 1\n");
	let now = Instant::now();
	std::thread::scope(|scope| {
		for _ in 0..16 {
			scope.spawn(|| {
				for _ in 0..200 {
					if let Ok(seat) = admit(&clients, ip("10.0.0.1"), now) {
						drop(seat);
					}
				}
			});
		}
	});
	assert!(admit(&clients, ip("10.0.0.1"), now).is_ok());
}

#[test]
fn a_full_table_recycled_under_churn_stays_at_its_bound_and_admits_everyone() {
	let clients = table("limit client-table 16\nlimit client-connections 1\n");
	let now = Instant::now();
	for round in 0..4u8 {
		for n in 0..64u8 {
			let seat = admit(&clients, IpAddr::from([10, 0, round, n]), now).expect("admitted");
			assert!(clients.len() <= 16);
			drop(seat);
		}
	}
	assert!(clients.len() <= 16);
}

#[test]
fn two_held_connections_of_one_client_charge_its_rate_once_at_one_instant() {
	let clients =
		table("limit client-connections 2\nlimit client-rate 1/m\nlimit client-burst 1\n");
	let now = Instant::now();
	let _first = clients.take_seat(ip("10.0.0.1"), now).expect("a seat");
	let _second = clients.take_seat(ip("10.0.0.1"), now).expect("a seat");
	let first = clients.charge_rate(ip("10.0.0.1"), now);
	let second = clients.charge_rate(ip("10.0.0.1"), now);
	assert_eq!(first, Ok(()));
	assert_eq!(second, Err(Refusal::new("limit.client-rate", 429)));
}

#[test]
fn a_rate_debt_survives_a_full_table_looking_for_an_entry_to_evict() {
	let clients = table("limit client-rate 1/m\nlimit client-table 16\n");
	let base = Instant::now();
	let at = |secs: u64| base + Duration::from_secs(secs);
	let idle = |clients: &Clients, client: IpAddr, now: Instant| {
		drop(admit(clients, client, now).expect("admitted"));
	};
	// The oldest entry: its rate is clear from `base + 60s`, so it is the one a full table may evict.
	idle(&clients, ip("10.0.0.2"), at(0));
	// The client whose debt must survive: its rate is owed until `base + 70s`.
	idle(&clients, ip("10.0.0.1"), at(10));
	for n in 3..=16 {
		idle(&clients, ip(&format!("10.0.0.{n}")), at(5));
	}
	assert_eq!(clients.len(), 16);
	// It holds a seat, uncharged, while another client arrives at `base + 61s` to a full table.
	let held = clients.take_seat(ip("10.0.0.1"), at(61)).expect("a seat");
	let _newcomer = clients
		.take_seat(ip("10.0.1.1"), at(61))
		.expect("the oldest idle entry is evicted");
	assert_eq!(clients.len(), 16);
	drop(held);
	// After the seat is released the entry still carries its rate debt.
	assert_eq!(
		clients.charge_rate(ip("10.0.0.1"), at(61)),
		Err(Refusal::new("limit.client-rate", 429))
	);
}
