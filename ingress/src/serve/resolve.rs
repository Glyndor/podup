//! The upstream's name, looked up at most once at a time and kept for [`TTL`]. A lookup runs in a task of its own, so a
//! request that gives up leaves nothing the resolver cannot finish: the answer, or the failure, goes to whoever waits.

use std::collections::HashMap;
use std::future::Future;
use std::io;
use std::net::IpAddr;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio::net::lookup_host;
use tokio::sync::watch;
use tokio::time::Instant;

/// How long a resolved upstream name is used before it is looked up again. A constant of the filter, not a limit on
/// client traffic: it bounds how long a change of address at the resolver goes unseen.
pub(crate) const TTL: Duration = Duration::from_secs(5);

/// One lookup: the name and the port in, the addresses out, in the order the resolver gave them.
pub(crate) type Lookup = Arc<
	dyn Fn(String, u16) -> Pin<Box<dyn Future<Output = io::Result<Vec<IpAddr>>> + Send>>
		+ Send
		+ Sync,
>;

/// The system's lookup of `name`: every address it returns, in its order.
fn system_lookup(
	name: String,
	port: u16,
) -> Pin<Box<dyn Future<Output = io::Result<Vec<IpAddr>>> + Send>> {
	Box::pin(async move {
		let addresses: Vec<IpAddr> = lookup_host((name.as_str(), port))
			.await?
			.map(|address| address.ip())
			.collect();
		if addresses.is_empty() {
			return Err(io::Error::other("no address"));
		}
		Ok(addresses)
	})
}

/// The outcome of a lookup: `None` while it runs.
type Outcome = Option<Result<Vec<IpAddr>, ()>>;

/// The name and the port a lookup is for: the same name on two ports is two entries.
type Key = (String, u16);

/// How many names the resolver keeps at once. The filter has one upstream, so this is headroom, not a working set: when
/// a new name arrives with the map full, the entry whose answer was stored first is dropped, and an entry still being
/// looked up is dropped only after every other entry. A dropped name is looked up again when it is next asked for.
const MAX_ENTRIES: usize = 16;

/// One name: its last answer, and the lookup in flight for it with the generation that started it.
#[derive(Default)]
struct Entry {
	cached: Option<(Vec<IpAddr>, Instant)>,
	pending: Option<(u64, watch::Receiver<Outcome>)>,
}

#[derive(Default)]
struct State {
	entries: HashMap<Key, Entry>,
	next_generation: u64,
}

/// Owned by a lookup task. If the task ends without storing its answer (the lookup panicked, or the future was
/// dropped), it clears the `pending` of its own key so the next request starts a new lookup instead of waiting on a
/// dead one.
struct PendingGuard {
	shared: Arc<Mutex<State>>,
	key: Key,
	generation: u64,
	armed: bool,
}

impl Drop for PendingGuard {
	fn drop(&mut self) {
		if self.armed {
			let mut state = self.shared.lock().unwrap_or_else(PoisonError::into_inner);
			finish_pending(&mut state, &self.key, self.generation);
		}
	}
}

/// Clears the lookup in flight for `key` if `generation` started it, and says whether it did. A lookup that was
/// dropped from the map, or replaced by a newer one for the same name, does not own the entry: it never clears the
/// newer lookup and never stores its answer into it.
fn finish_pending(state: &mut State, key: &Key, generation: u64) -> bool {
	let Some(entry) = state.entries.get_mut(key) else {
		return false;
	};
	if entry
		.pending
		.as_ref()
		.is_some_and(|(seen, _)| *seen == generation)
	{
		entry.pending = None;
		return true;
	}
	false
}

/// Makes room for one more name when the map is full. Entries without a lookup in flight go first, the one whose answer
/// was stored first before the others; among the entries still being looked up, the one whose lookup started first goes
/// first, so the choice never depends on the order of a hash map.
fn make_room(entries: &mut HashMap<Key, Entry>) {
	if entries.len() < MAX_ENTRIES {
		return;
	}
	let victim = entries
		.iter()
		.min_by_key(|(_, entry)| {
			(
				entry.pending.is_some(),
				entry.cached.as_ref().map(|(_, at)| *at),
				entry.pending.as_ref().map(|(generation, _)| *generation),
			)
		})
		.map(|(key, _)| key.clone());
	if let Some(key) = victim {
		entries.remove(&key);
	}
}

/// The resolver of the upstream name.
pub(crate) struct Resolver {
	lookup: Lookup,
	state: Arc<Mutex<State>>,
}

impl Resolver {
	/// The system's resolver: every address the system gives for a name, which a request tries in their order.
	pub(crate) fn system() -> Resolver {
		Resolver::with(Arc::new(system_lookup))
	}

	/// A resolver that uses `lookup`.
	pub(crate) fn with(lookup: Lookup) -> Resolver {
		Resolver {
			lookup,
			state: Arc::default(),
		}
	}

	/// The addresses of `name` on `port`: the cached ones while they are fresh, else the answer of the lookup in flight
	/// for that name and port, else a new lookup. Waits for that answer only; the lookup itself is never abandoned, so
	/// the caller's deadline can end the wait but not the lookup.
	pub(crate) async fn resolve(&self, name: &str, port: u16) -> Result<Vec<IpAddr>, ()> {
		let key: Key = (name.to_string(), port);
		let mut waiting = {
			let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
			let state = &mut *guard;
			if let Some((addresses, at)) = state
				.entries
				.get(&key)
				.and_then(|entry| entry.cached.as_ref())
			{
				if at.elapsed() < TTL {
					return Ok(addresses.clone());
				}
			}
			let running = state
				.entries
				.get(&key)
				.and_then(|entry| entry.pending.as_ref().map(|(_, waiting)| waiting.clone()));
			match running {
				Some(waiting) => waiting,
				None => {
					let generation = state.next_generation;
					state.next_generation += 1;
					let (sender, waiting) = watch::channel(None);
					if !state.entries.contains_key(&key) {
						make_room(&mut state.entries);
					}
					state.entries.entry(key.clone()).or_default().pending =
						Some((generation, waiting.clone()));
					let lookup = Arc::clone(&self.lookup);
					let shared = Arc::clone(&self.state);
					let (lookup_name, lookup_port) = key.clone();
					tokio::spawn(async move {
						let mut guard = PendingGuard {
							shared: Arc::clone(&shared),
							key: key.clone(),
							generation,
							armed: true,
						};
						let outcome = lookup(lookup_name, lookup_port).await;
						let mut state = shared.lock().unwrap_or_else(PoisonError::into_inner);
						let owned = finish_pending(&mut state, &key, generation);
						guard.armed = false;
						match outcome {
							Ok(addresses) => {
								if owned {
									if let Some(entry) = state.entries.get_mut(&key) {
										entry.cached = Some((addresses.clone(), Instant::now()));
									}
								}
								let _ = sender.send(Some(Ok(addresses)));
							}
							Err(_) => {
								let _ = sender.send(Some(Err(())));
							}
						}
					});
					waiting
				}
			}
		};
		let received = waiting
			.wait_for(Option::is_some)
			.await
			.map(|outcome| outcome.clone());
		match received {
			Ok(Some(result)) => result,
			_ => Err(()),
		}
	}

	/// Drops the cached answer of every name whose answer includes `address`, so the next request resolves that name
	/// again.
	pub(crate) fn forget(&self, address: IpAddr) {
		let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
		for entry in state.entries.values_mut() {
			if entry
				.cached
				.as_ref()
				.is_some_and(|(addresses, _)| addresses.contains(&address))
			{
				entry.cached = None;
			}
		}
	}
}

#[cfg(test)]
#[path = "resolve_tests.rs"]
pub(crate) mod tests;
