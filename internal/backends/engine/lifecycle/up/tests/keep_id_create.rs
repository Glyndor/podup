//! #1955: `keep-id` creates are issued one at a time, everything else stays
//! concurrent. Measured against a fake libpod socket whose handlers hold each
//! request open and record how many were in flight at once.
//!
//! The handlers block their thread (`std::thread::sleep` for creates, a
//! condition variable for starts), so the cases run on a multi-thread
//! runtime: on the default single-thread one a blocked handler would stall
//! every other request and the count could never exceed 1, with or without
//! the lock. The control case is what shows the harness can see concurrency
//! at all.
//!
//! Creates are held for a fixed 100 ms. Starts are held until two have been
//! in flight at once, or ten seconds pass, not for a fixed time, so the
//! overlap check does not depend on how fast the machine is.

#[cfg(unix)]
use crate::engine::fake_podman;
#[cfg(unix)]
use crate::engine::lifecycle::*;
#[cfg(unix)]
use std::sync::atomic::{AtomicUsize, Ordering};
#[cfg(unix)]
use std::sync::{Arc, Condvar, Mutex};
#[cfg(unix)]
use std::time::Duration;

/// Requests in flight right now, and the most seen at once.
#[cfg(unix)]
#[derive(Default)]
struct InFlight {
	now: AtomicUsize,
	max: AtomicUsize,
	/// Whether `peers` requests have ever been in flight together. Sticky: once
	/// set it stays set, so later requests do not wait out the limit alone.
	lock: Mutex<bool>,
	moved: Condvar,
}

#[cfg(unix)]
impl InFlight {
	fn hold(&self, d: Duration) {
		let n = self.now.fetch_add(1, Ordering::SeqCst) + 1;
		self.max.fetch_max(n, Ordering::SeqCst);
		std::thread::sleep(d);
		self.now.fetch_sub(1, Ordering::SeqCst);
	}

	/// Counts the request in, then waits while fewer than `peers` have been in
	/// flight at once and `limit` has not passed. Once `peers` have been seen
	/// together the flag is set for good, so every later caller returns at
	/// once. The count and the flag change under `lock`, so a peer's arrival
	/// cannot be missed.
	fn hold_until(&self, peers: usize, limit: Duration) {
		let mut state = self.lock.lock().unwrap();
		let n = self.now.fetch_add(1, Ordering::SeqCst) + 1;
		self.max.fetch_max(n, Ordering::SeqCst);
		if n >= peers {
			*state = true;
		}
		self.moved.notify_all();
		let (state, _) = self
			.moved
			.wait_timeout_while(state, limit, |reached| {
				!*reached && self.now.load(Ordering::SeqCst) < peers
			})
			.unwrap();
		self.now.fetch_sub(1, Ordering::SeqCst);
		self.moved.notify_all();
		drop(state);
	}
}

/// How long a start waits for a peer before giving up. It only costs time when
/// the test is going to fail: a healthy run releases every start as soon as two
/// are in flight, so the limit must be long enough for a slow runner to get the
/// second start there at all.
#[cfg(unix)]
const START_PEER_WAIT: Duration = Duration::from_secs(60);

/// `up` a three-replica service with the given `userns_mode` and return the
/// most creates and the most starts that were in flight at once.
#[cfg(unix)]
async fn max_in_flight(userns_mode: Option<&str>) -> (usize, usize) {
	let creates = Arc::new(InFlight::default());
	let starts = Arc::new(InFlight::default());
	let (c, s) = (creates.clone(), starts.clone());
	let fake = fake_podman::start(move |method, target| {
		if method == "GET" && target.contains("/containers/json") {
			(200, "[]".to_string())
		} else if method == "POST" && target.contains("/images/pull") {
			(200, String::new())
		} else if method == "POST" && target.contains("/containers/create") {
			c.hold(Duration::from_millis(100));
			(200, "{}".to_string())
		} else if method == "POST" && target.contains("/start") {
			s.hold_until(2, START_PEER_WAIT);
			(200, String::new())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let userns = userns_mode
		.map(|m| format!("    userns_mode: \"{m}\"\n"))
		.unwrap_or_default();
	let file = crate::parse_str(&format!(
		"services:\n  web:\n    image: img\n    scale: 3\n{userns}"
	))
	.unwrap();
	engine
		.up_with_options(&file, false, &[], &[], false, false, false, false)
		.await
		.expect("up against the fake must succeed");
	let seen = fake.requests.lock().unwrap();
	let count = |path: &str| {
		seen.iter()
			.filter(|r| r.contains("POST") && r.contains(path))
			.count()
	};
	assert_eq!(count("/containers/create"), 3, "{seen:?}");
	assert_eq!(count("/start"), 3, "{seen:?}");
	(
		creates.max.load(Ordering::SeqCst),
		starts.max.load(Ordering::SeqCst),
	)
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn keep_id_creates_run_one_at_a_time() {
	for mode in ["keep-id", "keep-id:uid=1000,gid=1000"] {
		let (creates, starts) = max_in_flight(Some(mode)).await;
		assert_eq!(creates, 1, "{mode}: creates in flight at once");
		assert!(
			starts > 1,
			"{mode}: starts must stay concurrent, saw {starts}"
		);
	}
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn creates_without_keep_id_stay_concurrent() {
	for mode in [None, Some("auto"), Some("host")] {
		let (creates, starts) = max_in_flight(mode).await;
		assert!(
			creates > 1,
			"{mode:?}: creates must stay concurrent, saw {creates}"
		);
		assert!(
			starts > 1,
			"{mode:?}: starts must stay concurrent, saw {starts}"
		);
	}
}
