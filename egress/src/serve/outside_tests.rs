use super::*;
use crate::serve::probe::{answers_from, outbound, outside};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, TryRecvError};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;

const TEN_SECONDS: Duration = Duration::from_secs(10);

fn ip(text: &str) -> IpAddr {
	text.parse().expect("literal address")
}

#[test]
fn rooted_adds_one_dot() {
	assert_eq!(rooted("example.org"), "example.org.");
	assert_eq!(rooted("example.org."), "example.org.");
	assert_eq!(rooted("example.org.."), "example.org.");
	assert_eq!(rooted("a"), "a.");
}

#[test]
fn unique_keeps_order_and_drops_repeats() {
	let input = [
		ip("10.0.0.1"),
		ip("10.0.0.2"),
		ip("10.0.0.1"),
		ip("::1"),
		ip("10.0.0.2"),
	];
	assert_eq!(
		unique(input.into_iter()),
		vec![ip("10.0.0.1"), ip("10.0.0.2"), ip("::1")]
	);
	assert!(unique(std::iter::empty()).is_empty());
}

#[tokio::test]
async fn the_network_connects_to_a_listener() {
	let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
	let address = listener.local_addr().expect("address");
	let accepted = tokio::time::timeout(TEN_SECONDS, async {
		let connected = Network.connect(address).await;
		let accepted = listener.accept().await;
		(connected.is_ok(), accepted.is_ok())
	})
	.await
	.expect("no timeout");
	assert_eq!(accepted, (true, true));
}

#[tokio::test]
async fn the_network_reports_a_refused_connection() {
	let std_listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
	let address = std_listener.local_addr().expect("address");
	drop(std_listener);
	let result = tokio::time::timeout(TEN_SECONDS, Network.connect(address))
		.await
		.expect("no timeout");
	assert!(result.is_err());
}

#[test]
fn a_client_of_the_inside_is_served() {
	let o = ip("10.89.50.2");
	assert!(!outside(
		ip("10.89.49.3"),
		ip("10.89.49.2"),
		o,
		&Ok(ip("10.89.49.2"))
	));
}

#[test]
fn a_client_that_connected_to_the_outbound_address_is_outside() {
	let o = ip("10.89.50.2");
	assert!(outside(
		ip("10.89.50.3"),
		ip("10.89.50.2"),
		o,
		&Ok(ip("10.89.50.2"))
	));
	assert!(outside(
		ip("10.89.49.3"),
		ip("10.89.50.2"),
		o,
		&Ok(ip("10.89.49.2"))
	));
}

#[test]
fn a_client_answered_from_the_outbound_address_is_outside() {
	let o = ip("10.89.50.2");
	assert!(outside(
		ip("10.89.50.4"),
		ip("10.89.49.2"),
		o,
		&Ok(ip("10.89.50.2"))
	));
}

#[test]
fn a_client_with_no_way_back_is_outside() {
	let o = ip("10.89.50.2");
	assert!(outside(
		ip("10.89.49.3"),
		ip("10.89.49.2"),
		o,
		&Err(io::Error::other("x"))
	));
}

#[test]
fn a_client_over_ipv6_is_outside() {
	let o = ip("10.89.50.2");
	assert!(outside(
		ip("fe80::1"),
		ip("10.89.49.2"),
		o,
		&Ok(ip("10.89.49.2"))
	));
	assert!(outside(
		ip("2001:db8::5"),
		ip("10.89.49.2"),
		o,
		&Ok(ip("10.89.49.2"))
	));
}

#[test]
fn mapped_addresses_are_judged_as_ipv4() {
	let o = ip("10.89.50.2");
	assert!(!outside(
		ip("::ffff:10.89.49.3"),
		ip("::ffff:10.89.49.2"),
		o,
		&Ok(ip("::ffff:10.89.49.2"))
	));
	assert!(outside(
		ip("::ffff:10.89.50.3"),
		ip("::ffff:10.89.50.2"),
		o,
		&Ok(ip("10.89.50.2"))
	));
	assert!(outside(
		ip("::ffff:10.89.50.4"),
		ip("::ffff:10.89.49.2"),
		o,
		&Ok(ip("::ffff:10.89.50.2"))
	));
}

#[test]
fn the_loopback_is_inside() {
	let o = ip("10.89.50.2");
	assert!(!outside(
		ip("127.0.0.1"),
		ip("127.0.0.1"),
		o,
		&Ok(ip("127.0.0.1"))
	));
}

#[test]
fn the_loopback_is_answered_from_the_loopback() {
	assert_eq!(
		answers_from(ip("127.0.0.1")).expect("answer"),
		ip("127.0.0.1")
	);
	assert_eq!(
		answers_from(ip("::ffff:127.0.0.1")).expect("answer"),
		ip("127.0.0.1")
	);
}

#[test]
fn an_ipv6_client_has_no_answer() {
	assert!(answers_from(ip("::1")).is_err());
	assert!(answers_from(ip("fe80::1")).is_err());
}

#[test]
fn outbound_is_a_real_address_or_an_error() {
	if let Ok(address) = outbound() {
		assert!(address.is_ipv4());
		assert!(!address.is_unspecified());
		assert!(!address.is_loopback());
	}
}

#[test]
fn the_network_answers_like_the_probe() {
	assert_eq!(
		Network.answers_from(ip("127.0.0.1")).expect("answer"),
		ip("127.0.0.1")
	);
}

#[test]
fn the_network_has_no_answer_for_an_ipv6_client() {
	assert!(Network.answers_from(ip("::1")).is_err());
}

#[test]
fn a_name_that_is_empty_or_a_dot_is_the_root() {
	assert_eq!(rooted(""), ".");
	assert_eq!(rooted("."), ".");
}

#[test]
fn a_client_is_judged_by_the_answer_not_by_its_own_address() {
	let o = ip("10.89.50.2");
	assert!(!outside(
		ip("10.89.50.2"),
		ip("10.89.49.2"),
		o,
		&Ok(ip("10.89.49.2"))
	));
}

#[test]
fn a_mapped_client_with_no_way_back_is_outside() {
	let o = ip("10.89.50.2");
	assert!(outside(
		ip("::ffff:10.89.49.3"),
		ip("10.89.49.2"),
		o,
		&Err(io::Error::other("x"))
	));
}

/// A lookup that reports its start on `started`, then waits on `gate` until the sender is dropped or sent to.
fn gated(
	started: mpsc::Sender<()>,
	gate: mpsc::Receiver<()>,
) -> impl FnOnce() -> io::Result<u8> + Send + 'static {
	move || {
		let _ = started.send(());
		let _ = gate.recv();
		Ok(1u8)
	}
}

/// Whether a start is reported on `started` within `within`. Polls without blocking the runtime.
async fn started_within(started: &mpsc::Receiver<()>, within: Duration) -> bool {
	let deadline = tokio::time::Instant::now() + within;
	loop {
		match started.try_recv() {
			Ok(()) => return true,
			Err(TryRecvError::Empty) if tokio::time::Instant::now() < deadline => {
				tokio::time::sleep(Duration::from_millis(10)).await;
			}
			Err(_) => return false,
		}
	}
}

#[tokio::test]
async fn a_lookup_keeps_its_slot_after_its_caller_stopped_waiting() {
	let slots: &'static Semaphore = Box::leak(Box::new(Semaphore::new(1)));
	let (started_tx, started_rx) = mpsc::channel();
	let (gate_tx, gate_rx) = mpsc::channel::<()>();
	let stopped = tokio::time::timeout(
		Duration::from_millis(200),
		bounded(slots, gated(started_tx, gate_rx)),
	)
	.await;
	assert!(stopped.is_err());
	assert!(started_within(&started_rx, Duration::from_secs(5)).await);
	assert_eq!(slots.available_permits(), 0);
	let second = tokio::time::timeout(Duration::from_millis(300), bounded(slots, || Ok(1u8))).await;
	assert!(second.is_err());
	drop(gate_tx);
	let third = tokio::time::timeout(Duration::from_secs(5), bounded(slots, || Ok(7u8)))
		.await
		.expect("no timeout");
	assert_eq!(third.expect("lookup"), 7);
	assert_eq!(slots.available_permits(), 1);
}

#[tokio::test]
async fn lookups_run_side_by_side_up_to_the_slots() {
	let slots: &'static Semaphore = Box::leak(Box::new(Semaphore::new(2)));
	let mut started = Vec::new();
	let mut gates = Vec::new();
	let mut tasks = Vec::new();
	for _ in 0..3 {
		let (started_tx, started_rx) = mpsc::channel();
		let (gate_tx, gate_rx) = mpsc::channel::<()>();
		started.push(started_rx);
		gates.push(gate_tx);
		tasks.push(tokio::spawn(bounded(slots, gated(started_tx, gate_rx))));
	}
	assert!(started_within(&started[0], Duration::from_secs(5)).await);
	assert!(started_within(&started[1], Duration::from_secs(5)).await);
	assert!(!started_within(&started[2], Duration::from_millis(300)).await);
	drop(gates);
	for task in tasks {
		let result = tokio::time::timeout(Duration::from_secs(5), task)
			.await
			.expect("no timeout")
			.expect("task");
		assert_eq!(result.expect("lookup"), 1);
	}
	assert_eq!(slots.available_permits(), 2);
}

#[tokio::test]
async fn a_lookup_that_fails_gives_its_error_and_its_slot_back() {
	let slots: &'static Semaphore = Box::leak(Box::new(Semaphore::new(1)));
	let result = bounded(slots, || {
		Err::<u8, _>(io::Error::from(io::ErrorKind::NotFound))
	})
	.await;
	assert_eq!(result.expect_err("error").kind(), io::ErrorKind::NotFound);
	assert_eq!(slots.available_permits(), 1);
}

#[tokio::test]
async fn a_caller_that_stops_waiting_for_a_slot_leaves_nothing_behind() {
	let slots: &'static Semaphore = Box::leak(Box::new(Semaphore::new(1)));
	let (started_tx, started_rx) = mpsc::channel();
	let (gate_tx, gate_rx) = mpsc::channel::<()>();
	let holder = tokio::spawn(bounded(slots, gated(started_tx, gate_rx)));
	assert!(started_within(&started_rx, Duration::from_secs(5)).await);
	let ran = Arc::new(AtomicBool::new(false));
	let flag = Arc::clone(&ran);
	let waiting = tokio::time::timeout(
		Duration::from_millis(200),
		bounded(slots, move || {
			flag.store(true, Ordering::SeqCst);
			Ok(2u8)
		}),
	)
	.await;
	assert!(waiting.is_err());
	drop(gate_tx);
	tokio::time::timeout(Duration::from_secs(5), holder)
		.await
		.expect("no timeout")
		.expect("task")
		.expect("lookup");
	tokio::time::sleep(Duration::from_millis(200)).await;
	assert!(!ran.load(Ordering::SeqCst));
	assert_eq!(slots.available_permits(), 1);
}

#[tokio::test]
async fn a_lookup_that_panics_gives_an_error_and_its_slot_back() {
	let slots: &'static Semaphore = Box::leak(Box::new(Semaphore::new(1)));
	let result = tokio::time::timeout(
		Duration::from_secs(5),
		bounded(slots, || -> io::Result<u8> { panic!("the lookup broke") }),
	)
	.await
	.expect("no timeout");
	assert!(result.is_err());
	let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
	while slots.available_permits() != 1 && tokio::time::Instant::now() < deadline {
		tokio::time::sleep(Duration::from_millis(10)).await;
	}
	assert_eq!(slots.available_permits(), 1);
	let again = tokio::time::timeout(Duration::from_secs(5), bounded(slots, || Ok(3u8)))
		.await
		.expect("no timeout");
	assert_eq!(again.expect("lookup"), 3);
}

#[tokio::test]
async fn a_real_lookup_waits_for_a_slot() {
	let held = tokio::time::timeout(
		Duration::from_secs(5),
		SLOTS.acquire_many(u32::try_from(LOOKUPS).expect("fits")),
	)
	.await
	.expect("no timeout")
	.expect("open");
	let blocked =
		tokio::time::timeout(Duration::from_millis(300), Network.resolve("localhost")).await;
	assert!(blocked.is_err());
	drop(held);
	let finished = tokio::time::timeout(TEN_SECONDS, Network.resolve("localhost")).await;
	assert!(finished.is_ok());
	let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
	while SLOTS.available_permits() != LOOKUPS && tokio::time::Instant::now() < deadline {
		tokio::time::sleep(Duration::from_millis(10)).await;
	}
	assert_eq!(SLOTS.available_permits(), LOOKUPS);
}
