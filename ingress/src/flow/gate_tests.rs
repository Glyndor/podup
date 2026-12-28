use super::*;
use crate::request::testkit::policy;

fn gate(extra: &str) -> Gate {
	Gate::new(&policy(extra).limits)
}

fn status(got: Result<Seat, Refusal>) -> u16 {
	got.map_or_else(|refusal| refusal.status, |_| 200)
}

/// One connection at `now`: a seat, then the rate of its request.
fn admit(gate: &Gate, now: Instant) -> Result<Seat, Refusal> {
	let seat = gate.take_seat()?;
	gate.charge_rate(now)?;
	Ok(seat)
}

#[test]
fn the_number_at_once() {
	let gate = gate("limit connections 2\n");
	let now = Instant::now();
	let first = admit(&gate, now);
	let second = admit(&gate, now);
	assert_eq!(status(admit(&gate, now)), 503);
	drop(first);
	assert_eq!(status(admit(&gate, now)), 200);
	drop(second);
}

#[test]
fn a_burst_and_then_the_rate() {
	let gate = gate("limit rate 1\nlimit burst 2\n");
	let start = Instant::now();
	assert_eq!(status(admit(&gate, start)), 200);
	assert_eq!(status(admit(&gate, start)), 200);
	assert_eq!(status(admit(&gate, start)), 429);
	let almost = start + Duration::from_millis(999);
	assert_eq!(status(admit(&gate, almost)), 429);
	let due = start + Duration::from_secs(1);
	assert_eq!(status(admit(&gate, due)), 200);
}

#[test]
fn the_highest_rate_has_an_interval() {
	let gate = gate("limit rate 100000\nlimit burst 1\n");
	let start = Instant::now();
	assert_eq!(status(admit(&gate, start)), 200);
	assert_eq!(status(admit(&gate, start + Duration::from_micros(9))), 429);
	assert_eq!(status(admit(&gate, start + Duration::from_micros(10))), 200);
}

#[test]
fn switched_off_admits_everything() {
	let gate = gate("limit connections off\n");
	let now = Instant::now();
	let seats: Vec<_> = (0..10_000).map(|_| admit(&gate, now)).collect();
	assert!(seats.iter().all(Result::is_ok));
}

#[test]
fn earlier_time_preserves_rate_debt() {
	let gate = gate("limit rate 1\nlimit burst 1\n");
	let start = Instant::now();
	assert_eq!(status(admit(&gate, start)), 200);
	assert_eq!(
		status(admit(&gate, start + Duration::from_millis(500))),
		429
	);
	assert_eq!(status(admit(&gate, start)), 429);
	assert_eq!(status(admit(&gate, start + Duration::from_secs(1))), 200);
	assert_eq!(status(admit(&gate, start + Duration::from_secs(1))), 429);
}

#[test]
fn a_rate_refusal_with_one_seat_gives_the_seat_back() {
	let gate = gate("limit connections 1\nlimit rate 1\nlimit burst 1\n");
	let now = Instant::now();
	let first = admit(&gate, now).expect("the first charge passes");
	assert_eq!(status(gate.take_seat()), 503);
	drop(first);
	assert_eq!(status(admit(&gate, now)), 429);
	assert_eq!(status(gate.take_seat()), 200);
}

#[test]
fn a_connection_refused_for_want_of_a_seat_spends_no_rate() {
	let gate = gate("limit connections 1\nlimit rate 1\nlimit burst 1\n");
	let start = Instant::now();
	let held = admit(&gate, start).expect("the first seat");
	assert_eq!(status(admit(&gate, start)), 503);
	drop(held);
	assert_eq!(status(admit(&gate, start + Duration::from_secs(1))), 200);
}

#[test]
fn a_rate_refusal_leaves_the_seats_as_they_were() {
	let gate = gate("limit connections 2\nlimit rate 1\nlimit burst 1\n");
	let start = Instant::now();
	let _first = admit(&gate, start).expect("the first request");
	assert_eq!(gate.charge_rate(start).map_err(|r| r.status), Err(429));
	let _second = gate.take_seat().expect("the second seat is still free");
	assert_eq!(gate.take_seat().map(|_| ()).map_err(|r| r.status), Err(503));
}

#[test]
fn two_tasks_asking_for_a_seat_at_once_never_hold_more_than_the_limit() {
	let gate = gate("limit connections 1\n");
	let now = Instant::now();
	let results: Vec<_> = std::thread::scope(|scope| {
		let handles: Vec<_> = (0..8).map(|_| scope.spawn(|| admit(&gate, now))).collect();
		handles
			.into_iter()
			.map(|h| h.join().expect("a task"))
			.collect()
	});
	assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
}

#[test]
fn two_connections_charge_the_global_rate_once_at_one_instant() {
	let gate = gate("limit connections 2\nlimit rate 1/m\nlimit burst 1\n");
	let now = Instant::now();
	let first = gate.take_seat().expect("a seat");
	let second = gate.take_seat().expect("a seat");
	assert_eq!(gate.charge_rate(now), Ok(()));
	assert_eq!(gate.charge_rate(now), Err(Refusal::new("limit.rate", 429)));
	drop((first, second));
}
