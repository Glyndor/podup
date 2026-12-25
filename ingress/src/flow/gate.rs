//! The limits on all requests together: a rate and a number at once.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::Instant;

use crate::policy::{Limits, Rate};
use crate::Refusal;

/// Whether a request arriving at `now` is within the rate. `tat` is when the next one would be due if they came
/// evenly; a burst may run ahead of it. It moves only when this rate check admits the request.
pub(crate) fn gcra(tat: &mut Instant, now: Instant, rate: &Rate) -> bool {
	let interval = Duration::from_micros(rate.interval_us);
	let allowance = interval.saturating_mul(rate.burst.saturating_sub(1));
	let due = (*tat).max(now);
	if due.duration_since(now) > allowance {
		return false;
	}
	*tat = due + interval;
	true
}

/// The global limits.
#[derive(Debug)]
pub struct Gate {
	seats: Option<Arc<Semaphore>>,
	rate: Option<Rate>,
	tat: Mutex<Option<Instant>>,
}

/// The seat of one request; dropping it frees it.
#[derive(Debug)]
pub struct Seat {
	_held: Option<OwnedSemaphorePermit>,
}

impl Gate {
	/// The gate these limits describe.
	pub fn new(limits: &Limits) -> Gate {
		Gate {
			seats: limits.connections.map(|n| Arc::new(Semaphore::new(n))),
			rate: limits.rate,
			tat: Mutex::new(None),
		}
	}

	/// Admits one request arriving at `now`: the rate first, then the number at once.
	///
	/// # Errors
	///
	/// `limit.rate` or `limit.connections`.
	pub fn admit(&self, now: Instant) -> Result<Seat, Refusal> {
		if let Some(rate) = &self.rate {
			let mut stored = self.tat.lock().unwrap_or_else(PoisonError::into_inner);
			let mut tat = stored.unwrap_or(now);
			if !gcra(&mut tat, now, rate) {
				return Err(Refusal::new("limit.rate", 429));
			}
			*stored = Some(tat);
		}
		let held = match &self.seats {
			Some(seats) => Some(
				Arc::clone(seats)
					.try_acquire_owned()
					.map_err(|_| Refusal::new("limit.connections", 503))?,
			),
			None => None,
		};
		Ok(Seat { _held: held })
	}
}

#[cfg(test)]
#[path = "gate_tests.rs"]
mod tests;
