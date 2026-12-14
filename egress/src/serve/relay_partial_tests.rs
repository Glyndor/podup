use super::{downward_end, pump, relay, silence, upward_end, Clock, End, Fault};

use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use tokio::io::{AsyncWrite, AsyncWriteExt};
use tokio::time::{sleep, timeout, Sleep};

use crate::serve::testkit::pair;

/// The longest any single wait in these tests may take before the test fails.
const WAIT: Duration = Duration::from_secs(10);

/// Takes at most `step` bytes at a time, each time after `pause`, and fails once it has taken `limit` bytes.
/// Once it has taken `stall_after` bytes it never takes another and never wakes the task again.
struct Slow {
	step: usize,
	pause: Duration,
	limit: Option<usize>,
	stall_after: Option<usize>,
	taken: usize,
	wait: Option<Pin<Box<Sleep>>>,
}

impl AsyncWrite for Slow {
	fn poll_write(
		mut self: Pin<&mut Self>,
		cx: &mut Context<'_>,
		bytes: &[u8],
	) -> Poll<io::Result<usize>> {
		if self.limit.is_some_and(|limit| self.taken >= limit) {
			return Poll::Ready(Err(io::Error::other("the writer is done")));
		}
		if self.stall_after.is_some_and(|stall| self.taken >= stall) {
			return Poll::Pending;
		}
		let pause = self.pause;
		let wait = self.wait.get_or_insert_with(|| Box::pin(sleep(pause)));
		if wait.as_mut().poll(cx).is_pending() {
			return Poll::Pending;
		}
		self.wait = None;
		let room = self.limit.map_or(usize::MAX, |limit| limit - self.taken);
		let taken = bytes.len().min(self.step).min(room);
		self.taken += taken;
		Poll::Ready(Ok(taken))
	}

	fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
		Poll::Ready(Ok(()))
	}

	fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
		Poll::Ready(Ok(()))
	}
}

#[tokio::test]
async fn a_write_that_fails_part_way_counts_what_was_taken() {
	let bytes = [7u8; 12];
	let from: &[u8] = &bytes;
	let writer = Slow {
		step: 5,
		pause: Duration::from_millis(1),
		limit: Some(5),
		stall_after: None,
		taken: 0,
		wait: None,
	};
	let clock = Clock::new();
	let count = AtomicU64::new(0);
	let result = timeout(WAIT, pump(from, writer, &clock, &count))
		.await
		.unwrap();
	assert!(matches!(result, Err(Fault::Write)));
	assert_eq!(count.load(Ordering::Relaxed), 5);
}

#[tokio::test]
async fn a_slow_receiver_that_keeps_taking_is_not_silent() {
	let bytes = [7u8; 12];
	let from: &[u8] = &bytes;
	let writer = Slow {
		step: 1,
		pause: Duration::from_millis(60),
		limit: None,
		stall_after: None,
		taken: 0,
		wait: None,
	};
	let clock = Clock::new();
	let count = AtomicU64::new(0);
	let outcome = timeout(WAIT, async {
		tokio::select! {
			done = pump(from, writer, &clock, &count) => Some(done),
			() = silence(&clock, Duration::from_millis(300)) => None,
		}
	})
	.await
	.unwrap();
	assert!(matches!(outcome, Some(Ok(()))));
	assert_eq!(count.load(Ordering::Relaxed), 12);
}

#[tokio::test]
async fn a_receiver_that_stops_taking_is_silent() {
	let bytes = [7u8; 12];
	let from: &[u8] = &bytes;
	let writer = Slow {
		step: 1,
		pause: Duration::from_millis(10),
		limit: None,
		stall_after: Some(4),
		taken: 0,
		wait: None,
	};
	let clock = Clock::new();
	let count = AtomicU64::new(0);
	let started = Instant::now();
	let outcome = timeout(WAIT, async {
		tokio::select! {
			done = pump(from, writer, &clock, &count) => Some(done),
			() = silence(&clock, Duration::from_millis(300)) => None,
		}
	})
	.await
	.unwrap();
	assert!(outcome.is_none());
	assert_eq!(count.load(Ordering::Relaxed), 4);
	assert!(started.elapsed() >= Duration::from_millis(250));
}

#[test]
fn a_failure_names_the_side_it_was_on() {
	assert!(matches!(upward_end(&Fault::Write), End::Upstream));
	assert!(matches!(downward_end(&Fault::Write), End::Client));
	assert!(matches!(upward_end(&Fault::Read), End::Client));
	assert!(matches!(downward_end(&Fault::Read), End::Upstream));
}

#[tokio::test]
async fn a_writer_that_takes_nothing_is_a_failure() {
	let bytes = [7u8; 12];
	let from: &[u8] = &bytes;
	let writer = Slow {
		step: 0,
		pause: Duration::from_millis(1),
		limit: None,
		stall_after: None,
		taken: 0,
		wait: None,
	};
	let clock = Clock::new();
	let count = AtomicU64::new(0);
	let result = timeout(Duration::from_secs(5), pump(from, writer, &clock, &count))
		.await
		.expect("the writer gave up within 5 seconds");
	assert!(matches!(result, Err(Fault::Write)));
	assert_eq!(count.load(Ordering::Relaxed), 0);
}

#[tokio::test]
async fn a_side_that_only_closes_its_direction_does_not_end_the_relay() {
	let (mut client_far, mut client_near) = pair().await;
	let (mut upstream_near, _upstream_far) = pair().await;
	client_far
		.shutdown()
		.await
		.expect("the client closes its write half");
	let started = Instant::now();
	let relayed = timeout(
		Duration::from_secs(10),
		relay(
			&mut client_near,
			&mut upstream_near,
			Duration::from_millis(300),
		),
	)
	.await
	.expect("the relay ended within 10 seconds");
	assert_eq!(relayed.up, 0);
	assert_eq!(relayed.down, 0);
	assert!(matches!(relayed.end, End::Idle));
	assert!(started.elapsed() >= Duration::from_millis(250));
}
