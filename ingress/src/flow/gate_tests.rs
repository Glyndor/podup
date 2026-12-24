use super::*;
use crate::request::testkit::policy;

fn gate(extra: &str) -> Gate {
	Gate::new(&policy(extra).limits)
}

fn status(got: Result<Seat, Refusal>) -> u16 {
	got.map_or_else(|refusal| refusal.status, |_| 200)
}

#[test]
fn the_number_at_once() {
	let gate = gate("limit connections 2\n");
	let now = Instant::now();
	let first = gate.admit(now);
	let second = gate.admit(now);
	assert_eq!(status(gate.admit(now)), 503);
	drop(first);
	assert_eq!(status(gate.admit(now)), 200);
	drop(second);
}

#[test]
fn a_burst_and_then_the_rate() {
	let gate = gate("limit rate 1\nlimit burst 2\n");
	let start = Instant::now();
	assert_eq!(status(gate.admit(start)), 200);
	assert_eq!(status(gate.admit(start)), 200);
	assert_eq!(status(gate.admit(start)), 429);
	let almost = start + Duration::from_millis(999);
	assert_eq!(status(gate.admit(almost)), 429);
	let due = start + Duration::from_secs(1);
	assert_eq!(status(gate.admit(due)), 200);
}

#[test]
fn the_highest_rate_has_an_interval() {
	let gate = gate("limit rate 100000\nlimit burst 1\n");
	let start = Instant::now();
	assert_eq!(status(gate.admit(start)), 200);
	assert_eq!(status(gate.admit(start + Duration::from_micros(9))), 429);
	assert_eq!(status(gate.admit(start + Duration::from_micros(10))), 200);
}

#[test]
fn switched_off_admits_everything() {
	let gate = gate("limit connections off\n");
	let now = Instant::now();
	let seats: Vec<_> = (0..10_000).map(|_| gate.admit(now)).collect();
	assert!(seats.iter().all(Result::is_ok));
}

#[test]
fn earlier_time_preserves_rate_debt() {
	let gate = gate("limit rate 1\nlimit burst 1\n");
	let start = Instant::now();
	assert_eq!(status(gate.admit(start)), 200);
	assert_eq!(status(gate.admit(start + Duration::from_millis(500))), 429);
	assert_eq!(status(gate.admit(start)), 429);
	assert_eq!(status(gate.admit(start + Duration::from_secs(1))), 200);
	assert_eq!(status(gate.admit(start + Duration::from_secs(1))), 429);
}

#[test]
fn the_rate_is_judged_before_the_seats_so_a_seat_refusal_is_never_reached() {
	let gate = gate("limit connections 1\nlimit rate 1\nlimit burst 1\n");
	let start = Instant::now();
	let _held = gate.admit(start).expect("the first seat");
	assert_eq!(status(gate.admit(start)), 429);
	assert_eq!(status(gate.admit(start)), 429);
}

#[test]
fn two_tasks_asking_for_a_seat_at_once_never_hold_more_than_the_limit() {
	let gate = gate("limit connections 1\n");
	let now = Instant::now();
	let results: Vec<_> = std::thread::scope(|scope| {
		let handles: Vec<_> = (0..8).map(|_| scope.spawn(|| gate.admit(now))).collect();
		handles
			.into_iter()
			.map(|h| h.join().expect("a task"))
			.collect()
	});
	assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
}
