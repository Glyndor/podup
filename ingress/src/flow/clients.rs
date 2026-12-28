//! The limits per client: a rate and a number at once, kept in a table of bounded size.

use std::collections::{BTreeSet, HashMap};
use std::net::IpAddr;
use std::sync::{Arc, Mutex, PoisonError};

use tokio::time::Instant;

use super::gate::gcra;
use crate::policy::{Limits, Rate, TableFull};
use crate::Refusal;

/// What names a client: an IPv4 address, or the leading bits of an IPv6 one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Key {
	V4(u32),
	V6(u128),
}

#[derive(Debug)]
struct Entry {
	held: usize,
	tat: Instant,
	seq: u64,
}

/// The entries, and those with nothing held, ordered by when their rate is clear again.
#[derive(Debug, Default)]
struct State {
	entries: HashMap<Key, Entry>,
	idle: BTreeSet<(Instant, u64, Key)>,
	next: u64,
}

/// The per-client limits.
#[derive(Debug)]
pub struct Clients {
	connections: Option<usize>,
	rate: Option<Rate>,
	table: usize,
	prefix: u8,
	full: TableFull,
	state: Arc<Mutex<State>>,
}

/// The seat of one request of one client; dropping it frees it.
#[derive(Debug)]
pub struct ClientSeat {
	held: Option<(Arc<Mutex<State>>, Key)>,
}

impl Drop for ClientSeat {
	fn drop(&mut self) {
		let Some((state, key)) = &self.held else {
			return;
		};
		let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);
		let State { entries, idle, .. } = &mut *state;
		if let Some(entry) = entries.get_mut(key) {
			entry.held = entry.held.saturating_sub(1);
			if entry.held == 0 {
				idle.insert((entry.tat, entry.seq, *key));
			}
		}
	}
}

impl Clients {
	/// The table these limits describe.
	pub fn new(limits: &Limits, full: TableFull) -> Clients {
		Clients {
			connections: limits.client_connections,
			rate: limits.client_rate,
			table: limits.client_table,
			prefix: limits.client_v6_prefix,
			full,
			state: Arc::default(),
		}
	}

	fn key(&self, client: IpAddr) -> Key {
		match client.to_canonical() {
			IpAddr::V4(address) => Key::V4(u32::from(address)),
			IpAddr::V6(address) => {
				let mask = if self.prefix >= 128 {
					u128::MAX
				} else {
					!(u128::MAX >> self.prefix)
				};
				Key::V6(u128::from(address) & mask)
			}
		}
	}

	/// Takes a seat for one connection of `client` arriving at `now`. With no per-client limit nothing is kept. A
	/// connection that gets no seat spends no rate.
	///
	/// # Errors
	///
	/// `limit.client-connections`, or `limit.client-table` when the table is full of entries that still hold a limit.
	pub fn take_seat(&self, client: IpAddr, now: Instant) -> Result<ClientSeat, Refusal> {
		let untracked = ClientSeat { held: None };
		if self.connections.is_none() && self.rate.is_none() {
			return Ok(untracked);
		}
		let key = self.key(client);
		let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
		if !state.entries.contains_key(&key) {
			if state.entries.len() >= self.table {
				match state.idle.first().copied() {
					Some(oldest) if oldest.0 <= now => {
						state.idle.remove(&oldest);
						state.entries.remove(&oldest.2);
					}
					_ => {
						return match self.full {
							TableFull::Allow => Ok(untracked),
							TableFull::Refuse => Err(Refusal::new("limit.client-table", 503)),
						}
					}
				}
			}
			let seq = state.next;
			state.next += 1;
			let entry = Entry {
				held: 0,
				tat: now,
				seq,
			};
			state.entries.insert(key, entry);
			state.idle.insert((now, seq, key));
		}
		let State { entries, idle, .. } = &mut *state;
		let Some(entry) = entries.get_mut(&key) else {
			return Ok(untracked);
		};
		if entry.held == 0 {
			idle.remove(&(entry.tat, entry.seq, key));
		}
		let full = self.connections.is_some_and(|max| entry.held >= max);
		if full {
			return Err(Refusal::new("limit.client-connections", 429));
		}
		entry.held += 1;
		Ok(ClientSeat {
			held: Some((Arc::clone(&self.state), key)),
		})
	}

	/// Charges one request of `client` arriving at `now` to the client's rate. It is called once per request, after
	/// its head is read. A client with no entry is not tracked and is not charged.
	///
	/// # Errors
	///
	/// `limit.client-rate`.
	pub fn charge_rate(&self, client: IpAddr, now: Instant) -> Result<(), Refusal> {
		let Some(rate) = &self.rate else {
			return Ok(());
		};
		let key = self.key(client);
		let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
		let State { entries, idle, .. } = &mut *state;
		let Some(entry) = entries.get_mut(&key) else {
			return Ok(());
		};
		if entry.held == 0 {
			idle.remove(&(entry.tat, entry.seq, key));
		}
		let admitted = gcra(&mut entry.tat, now, rate);
		if entry.held == 0 {
			idle.insert((entry.tat, entry.seq, key));
		}
		if admitted {
			Ok(())
		} else {
			Err(Refusal::new("limit.client-rate", 429))
		}
	}

	/// How many clients have an entry.
	pub fn len(&self) -> usize {
		let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
		state.entries.len()
	}

	/// Whether no client has an entry.
	pub fn is_empty(&self) -> bool {
		self.len() == 0
	}
}

#[cfg(test)]
#[path = "clients_tests.rs"]
mod tests;
