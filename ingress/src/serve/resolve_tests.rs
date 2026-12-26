//! The resolver: one lookup at a time, the expiry of a cached answer, the lookup that fails, and the system lookup.

use std::future::Future;
use std::io;
use std::net::{IpAddr, Ipv4Addr};
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::PoisonError;
use tokio::sync::Semaphore;

use super::*;

/// What the fake lookup did: how many times it ran, and how many ran at once at most.
#[derive(Clone, Default)]
pub(crate) struct Counts {
	pub(crate) calls: Arc<AtomicUsize>,
	pub(crate) flight: Arc<AtomicUsize>,
	pub(crate) peak: Arc<AtomicUsize>,
}

/// A resolver whose lookups answer `answer` (or fail) after `delay`.
pub(crate) fn fake(answer: Option<IpAddr>, delay: Duration) -> (Arc<Resolver>, Counts) {
	fake_with(answer.map(|address| vec![address]), delay)
}

/// A resolver whose lookups answer `answers`, in that order, or fail when there are none, after `delay`.
pub(crate) fn fake_with(answers: Option<Vec<IpAddr>>, delay: Duration) -> (Arc<Resolver>, Counts) {
	let counts = Counts::default();
	let seen = counts.clone();
	let lookup: Lookup = Arc::new(
		move |_name: String,
		      _port: u16|
		      -> Pin<Box<dyn Future<Output = io::Result<Vec<IpAddr>>> + Send>> {
			let seen = seen.clone();
			let answers = answers.clone();
			Box::pin(async move {
				seen.calls.fetch_add(1, Ordering::SeqCst);
				let now = seen.flight.fetch_add(1, Ordering::SeqCst) + 1;
				seen.peak.fetch_max(now, Ordering::SeqCst);
				tokio::time::sleep(delay).await;
				seen.flight.fetch_sub(1, Ordering::SeqCst);
				answers.ok_or_else(|| io::Error::other("no such host"))
			})
		},
	);
	(Arc::new(Resolver::with(lookup)), counts)
}

#[tokio::test]
async fn a_failed_lookup_is_not_kept_and_the_next_request_looks_the_name_up_again() {
	let calls = Arc::new(AtomicUsize::new(0));
	let seen = Arc::clone(&calls);
	let lookup: Lookup = Arc::new(
		move |_name: String,
		      _port: u16|
		      -> Pin<Box<dyn Future<Output = io::Result<Vec<IpAddr>>> + Send>> {
			let seen = Arc::clone(&seen);
			Box::pin(async move {
				if seen.fetch_add(1, Ordering::SeqCst) == 0 {
					Err(io::Error::other("no such host"))
				} else {
					Ok(vec![Ipv4Addr::LOCALHOST.into()])
				}
			})
		},
	);
	let resolver = Resolver::with(lookup);
	assert_eq!(resolver.resolve("app.test", 80).await, Err(()));
	assert_eq!(
		resolver.resolve("app.test", 80).await,
		Ok(vec![IpAddr::from(Ipv4Addr::LOCALHOST)])
	);
	assert_eq!(calls.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn a_lookup_that_panics_does_not_leave_the_name_stuck() {
	let calls = Arc::new(AtomicUsize::new(0));
	let seen = Arc::clone(&calls);
	let lookup: Lookup = Arc::new(
		move |_name: String,
		      _port: u16|
		      -> Pin<Box<dyn Future<Output = io::Result<Vec<IpAddr>>> + Send>> {
			if seen.fetch_add(1, Ordering::SeqCst) == 0 {
				panic!("the lookup died");
			}
			Box::pin(async { Ok(vec![Ipv4Addr::LOCALHOST.into()]) })
		},
	);
	let resolver = Resolver::with(lookup);
	assert_eq!(resolver.resolve("app.test", 80).await, Err(()));
	assert_eq!(
		resolver.resolve("app.test", 80).await,
		Ok(vec![IpAddr::from(Ipv4Addr::LOCALHOST)])
	);
	assert_eq!(calls.load(Ordering::SeqCst), 2);
}

#[tokio::test(start_paused = true)]
async fn a_cached_address_is_used_for_less_than_the_ttl_and_looked_up_again_at_it() {
	let (resolver, counts) = fake(Some(Ipv4Addr::LOCALHOST.into()), Duration::ZERO);
	assert!(resolver.resolve("app.test", 80).await.is_ok());
	tokio::time::advance(TTL - Duration::from_millis(100)).await;
	assert!(resolver.resolve("app.test", 80).await.is_ok());
	assert_eq!(counts.calls.load(Ordering::SeqCst), 1);
	tokio::time::advance(Duration::from_millis(100)).await;
	assert!(resolver.resolve("app.test", 80).await.is_ok());
	assert_eq!(counts.calls.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn the_system_resolver_resolves_localhost_to_a_loopback_address() {
	let addresses = Resolver::system()
		.resolve("localhost", 8080)
		.await
		.expect("localhost resolves");
	assert!(!addresses.is_empty(), "{addresses:?}");
	assert!(addresses.iter().all(IpAddr::is_loopback), "{addresses:?}");
}

#[tokio::test]
async fn forgetting_another_address_keeps_the_cached_one() {
	let (resolver, counts) = fake(Some(Ipv4Addr::LOCALHOST.into()), Duration::ZERO);
	assert!(resolver.resolve("app.test", 80).await.is_ok());
	resolver.forget(Ipv4Addr::new(192, 0, 2, 1).into());
	assert!(resolver.resolve("app.test", 80).await.is_ok());
	assert_eq!(counts.calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn the_cached_answer_is_kept_per_name() {
	let lookup: Lookup = Arc::new(
		move |name: String,
		      _port: u16|
		      -> Pin<Box<dyn Future<Output = io::Result<Vec<IpAddr>>> + Send>> {
			let address = if name == "b.test" {
				Ipv4Addr::new(127, 0, 0, 2)
			} else {
				Ipv4Addr::LOCALHOST
			};
			Box::pin(async move { Ok(vec![address.into()]) })
		},
	);
	let resolver = Resolver::with(lookup);
	assert_eq!(
		resolver.resolve("a.test", 80).await,
		Ok(vec![IpAddr::from(Ipv4Addr::LOCALHOST)])
	);
	assert_eq!(
		resolver.resolve("b.test", 80).await,
		Ok(vec![IpAddr::from(Ipv4Addr::new(127, 0, 0, 2))])
	);
}

/// How many names the resolver holds now.
fn held(resolver: &Resolver) -> usize {
	resolver
		.state
		.lock()
		.unwrap_or_else(PoisonError::into_inner)
		.entries
		.len()
}

#[tokio::test]
async fn two_names_looked_up_together_each_run_their_own_lookup() {
	let (resolver, counts) = fake(Some(Ipv4Addr::LOCALHOST.into()), Duration::from_millis(50));
	let (first, second) = tokio::join!(
		resolver.resolve("a.test", 80),
		resolver.resolve("b.test", 80)
	);
	assert!(first.is_ok() && second.is_ok());
	assert_eq!(counts.calls.load(Ordering::SeqCst), 2);
	assert_eq!(counts.peak.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn the_same_name_on_two_ports_is_two_entries() {
	let (resolver, counts) = fake(Some(Ipv4Addr::LOCALHOST.into()), Duration::ZERO);
	assert!(resolver.resolve("app.test", 80).await.is_ok());
	assert!(resolver.resolve("app.test", 8080).await.is_ok());
	assert_eq!(counts.calls.load(Ordering::SeqCst), 2);
	assert_eq!(held(&resolver), 2);
}

#[tokio::test(start_paused = true)]
async fn a_seventeenth_name_evicts_the_one_stored_first() {
	let (resolver, counts) = fake(Some(Ipv4Addr::LOCALHOST.into()), Duration::ZERO);
	// One millisecond between the answers, so the order in which they were stored is clear.
	for n in 0..16 {
		assert!(resolver.resolve(&format!("n{n}.test"), 80).await.is_ok());
		tokio::time::advance(Duration::from_millis(1)).await;
	}
	assert_eq!(held(&resolver), 16);
	assert!(resolver.resolve("n16.test", 80).await.is_ok());
	assert_eq!(held(&resolver), 16);
	assert_eq!(counts.calls.load(Ordering::SeqCst), 17);
	// `n0` was the one dropped, so it is looked up again; `n1` is still cached.
	assert!(resolver.resolve("n1.test", 80).await.is_ok());
	assert_eq!(counts.calls.load(Ordering::SeqCst), 17);
	assert!(resolver.resolve("n0.test", 80).await.is_ok());
	assert_eq!(counts.calls.load(Ordering::SeqCst), 18);
}

#[tokio::test]
async fn the_map_never_grows_past_its_bound() {
	let (resolver, _counts) = fake(Some(Ipv4Addr::LOCALHOST.into()), Duration::ZERO);
	for n in 0..40 {
		assert!(resolver.resolve(&format!("m{n}.test"), 80).await.is_ok());
		assert!(held(&resolver) <= MAX_ENTRIES);
	}
	assert_eq!(held(&resolver), MAX_ENTRIES);
}

/// Spawns a `resolve` of `name`, so that it runs while the test moves the clock.
fn ask(resolver: &Arc<Resolver>, name: &str) -> tokio::task::JoinHandle<Result<Vec<IpAddr>, ()>> {
	let (resolver, name) = (Arc::clone(resolver), name.to_string());
	tokio::spawn(async move { resolver.resolve(&name, 80).await })
}

/// Lets every spawned task run until it waits on the clock or on an answer.
async fn settle() {
	for _ in 0..5 {
		tokio::task::yield_now().await;
	}
}

#[tokio::test(start_paused = true)]
async fn an_evicted_lookup_still_in_flight_does_not_clear_the_lookup_that_replaced_it() {
	let (resolver, counts) = fake(Some(Ipv4Addr::LOCALHOST.into()), Duration::from_secs(10));
	let mut asks = Vec::new();
	for n in 0..17 {
		asks.push(ask(&resolver, &format!("n{n}.test")));
		settle().await;
	}
	// `n0` was the first lookup started, so it is the one dropped to make room for `n16`.
	assert_eq!(counts.calls.load(Ordering::SeqCst), 17);
	assert_eq!(held(&resolver), 16);
	tokio::time::advance(Duration::from_secs(1)).await;
	let again = ask(&resolver, "n0.test");
	settle().await;
	assert_eq!(counts.calls.load(Ordering::SeqCst), 18);
	// The first `n0` lookup finishes at t=10 and must not clear or fill the newer one, which finishes at t=11.
	tokio::time::advance(Duration::from_millis(9500)).await;
	settle().await;
	let joined = ask(&resolver, "n0.test");
	settle().await;
	assert_eq!(
		counts.calls.load(Ordering::SeqCst),
		18,
		"joined the newer lookup"
	);
	assert!(
		!joined.is_finished(),
		"the newer lookup is still running at t=10.5"
	);
	let first = asks.remove(0);
	assert_eq!(
		first.await.unwrap(),
		Ok(vec![IpAddr::from(Ipv4Addr::LOCALHOST)])
	);
	assert_eq!(
		joined.await.unwrap(),
		Ok(vec![IpAddr::from(Ipv4Addr::LOCALHOST)])
	);
	assert_eq!(
		again.await.unwrap(),
		Ok(vec![IpAddr::from(Ipv4Addr::LOCALHOST)])
	);
	assert_eq!(counts.calls.load(Ordering::SeqCst), 18);
}

#[tokio::test(start_paused = true)]
async fn an_entry_still_in_flight_is_dropped_only_after_every_cached_one() {
	let calls = Arc::new(AtomicUsize::new(0));
	let seen = Arc::clone(&calls);
	let lookup: Lookup = Arc::new(
		move |name: String,
		      _port: u16|
		      -> Pin<Box<dyn Future<Output = io::Result<Vec<IpAddr>>> + Send>> {
			seen.fetch_add(1, Ordering::SeqCst);
			let delay = if name == "slow.test" {
				Duration::from_secs(10)
			} else {
				Duration::ZERO
			};
			Box::pin(async move {
				tokio::time::sleep(delay).await;
				Ok(vec![Ipv4Addr::LOCALHOST.into()])
			})
		},
	);
	let resolver = Arc::new(Resolver::with(lookup));
	let slow = ask(&resolver, "slow.test");
	settle().await;
	for n in 0..15 {
		assert!(resolver.resolve(&format!("n{n}.test"), 80).await.is_ok());
		tokio::time::advance(Duration::from_millis(1)).await;
	}
	assert_eq!(held(&resolver), 16);
	assert!(resolver.resolve("n15.test", 80).await.is_ok());
	assert_eq!(held(&resolver), 16);
	assert_eq!(calls.load(Ordering::SeqCst), 17);
	// `slow.test` was kept: asking for it joins its lookup, and `n0` (the oldest cached answer) was the one dropped.
	let joined = ask(&resolver, "slow.test");
	settle().await;
	assert_eq!(calls.load(Ordering::SeqCst), 17);
	assert!(resolver.resolve("n0.test", 80).await.is_ok());
	assert_eq!(calls.load(Ordering::SeqCst), 18);
	assert_eq!(
		joined.await.unwrap(),
		Ok(vec![IpAddr::from(Ipv4Addr::LOCALHOST)])
	);
	assert_eq!(
		slow.await.unwrap(),
		Ok(vec![IpAddr::from(Ipv4Addr::LOCALHOST)])
	);
}

#[tokio::test]
async fn two_concurrent_asks_for_one_name_share_one_lookup() {
	let (resolver, counts) = fake(Some(Ipv4Addr::LOCALHOST.into()), Duration::from_millis(50));
	let (first, second) = tokio::join!(
		resolver.resolve("a.test", 80),
		resolver.resolve("a.test", 80)
	);
	assert_eq!(first, Ok(vec![IpAddr::from(Ipv4Addr::LOCALHOST)]));
	assert_eq!(second, Ok(vec![IpAddr::from(Ipv4Addr::LOCALHOST)]));
	assert_eq!(counts.calls.load(Ordering::SeqCst), 1);
	assert_eq!(counts.peak.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn two_concurrent_asks_whose_lookup_fails_both_get_the_failure() {
	let (resolver, counts) = fake(None, Duration::from_millis(50));
	let (first, second) = tokio::join!(
		resolver.resolve("a.test", 80),
		resolver.resolve("a.test", 80)
	);
	assert_eq!((first, second), (Err(()), Err(())));
	assert_eq!(counts.calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn forgetting_the_cached_address_makes_the_next_ask_look_the_name_up() {
	let (resolver, counts) = fake(Some(Ipv4Addr::LOCALHOST.into()), Duration::ZERO);
	assert!(resolver.resolve("app.test", 80).await.is_ok());
	resolver.forget(Ipv4Addr::LOCALHOST.into());
	assert!(resolver.resolve("app.test", 80).await.is_ok());
	assert_eq!(counts.calls.load(Ordering::SeqCst), 2);
}

/// A lookup that waits for the semaphore before it answers.
fn gated() -> (Lookup, Arc<Semaphore>, Arc<AtomicUsize>) {
	let gate = Arc::new(Semaphore::new(0));
	let calls = Arc::new(AtomicUsize::new(0));
	let seen = calls.clone();
	let held = gate.clone();
	let lookup: Lookup = Arc::new(
		move |_name: String,
		      _port: u16|
		      -> Pin<Box<dyn Future<Output = io::Result<Vec<IpAddr>>> + Send>> {
			let held = held.clone();
			let seen = seen.clone();
			Box::pin(async move {
				seen.fetch_add(1, Ordering::SeqCst);
				let _permit = held.acquire().await.expect("the gate is open");
				Ok(vec![Ipv4Addr::LOCALHOST.into()])
			})
		},
	);
	(lookup, gate, calls)
}

/// Twenty names at once: every one of them answers, and the map stays bounded.
#[tokio::test]
async fn twenty_names_at_once_all_answer_and_the_map_stays_bounded() {
	let (lookup, gate, calls) = gated();
	let resolver = Arc::new(Resolver::with(lookup));
	let mut waits = Vec::new();
	for n in 0..20 {
		let resolver = Arc::clone(&resolver);
		waits.push(tokio::spawn(async move {
			resolver.resolve(&format!("n{n}.test"), 80).await
		}));
	}
	while calls.load(Ordering::SeqCst) < 20 {
		tokio::time::sleep(Duration::from_millis(2)).await;
	}
	assert!(
		held(&resolver) <= MAX_ENTRIES,
		"the map grew past its bound"
	);
	gate.add_permits(32);
	for wait in waits {
		assert!(wait.await.unwrap().is_ok(), "a waiter got nothing");
	}
	assert!(
		held(&resolver) <= MAX_ENTRIES,
		"the map grew past its bound"
	);
}

/// The seventeenth name finds every entry with a lookup in flight, so the victim is one of them.
/// The evicted waiter must still get its answer.
#[tokio::test]
async fn an_in_flight_entry_evicted_from_the_map_still_answers_its_waiter() {
	let (lookup, gate, calls) = gated();
	let resolver = Arc::new(Resolver::with(lookup));
	let mut waits = Vec::new();
	for n in 0..16 {
		let resolver = Arc::clone(&resolver);
		waits.push(tokio::spawn(async move {
			resolver.resolve(&format!("n{n}.test"), 80).await
		}));
	}
	while calls.load(Ordering::SeqCst) < 16 {
		tokio::time::sleep(Duration::from_millis(2)).await;
	}
	let seventeenth = {
		let resolver = Arc::clone(&resolver);
		tokio::spawn(async move { resolver.resolve("n16.test", 80).await })
	};
	while calls.load(Ordering::SeqCst) < 17 {
		tokio::time::sleep(Duration::from_millis(2)).await;
	}
	assert!(
		held(&resolver) <= MAX_ENTRIES,
		"the map grew past its bound"
	);
	gate.add_permits(32);
	for wait in waits {
		assert!(
			wait.await.unwrap().is_ok(),
			"a waiter of an evicted entry got nothing"
		);
	}
	assert!(seventeenth.await.unwrap().is_ok());
}

/// A lookup that ends late must not clear the lookup that came after it.
#[test]
fn a_generation_that_does_not_match_leaves_the_newer_lookup_alone() {
	let key: Key = ("app.test".to_string(), 80);
	let mut state = State::default();
	let (_sender, waiting) = watch::channel(None);
	state.entries.insert(
		key.clone(),
		Entry {
			cached: None,
			pending: Some((7, waiting)),
		},
	);
	finish_pending(&mut state, &key, 3);
	assert!(
		state.entries.get(&key).unwrap().pending.is_some(),
		"an old generation cleared the newer lookup"
	);
	finish_pending(&mut state, &key, 7);
	assert!(
		state.entries.get(&key).unwrap().pending.is_none(),
		"its own generation did not clear it"
	);
}

#[tokio::test]
async fn an_answer_keeps_every_address_in_the_order_the_lookup_gave_them() {
	let addresses: Vec<IpAddr> = vec![
		Ipv4Addr::new(127, 0, 0, 2).into(),
		Ipv4Addr::LOCALHOST.into(),
	];
	let (resolver, counts) = fake_with(Some(addresses.clone()), Duration::ZERO);
	assert_eq!(
		resolver.resolve("app.test", 80).await,
		Ok(addresses.clone())
	);
	assert_eq!(resolver.resolve("app.test", 80).await, Ok(addresses));
	assert_eq!(counts.calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn forgetting_one_address_of_an_answer_drops_the_whole_answer() {
	let (resolver, counts) = fake_with(
		Some(vec![
			Ipv4Addr::LOCALHOST.into(),
			Ipv4Addr::new(127, 0, 0, 2).into(),
		]),
		Duration::ZERO,
	);
	assert!(resolver.resolve("app.test", 80).await.is_ok());
	resolver.forget(Ipv4Addr::new(127, 0, 0, 2).into());
	assert!(resolver.resolve("app.test", 80).await.is_ok());
	assert_eq!(counts.calls.load(Ordering::SeqCst), 2);
}
