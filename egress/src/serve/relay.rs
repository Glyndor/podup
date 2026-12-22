//! Passes bytes between a client and its destination, both ways at once, until both sides are done or neither has
//! moved a byte for the idle limit.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::Instant;

/// How many bytes one read takes at most.
const CHUNK: usize = 16 * 1024;

/// Why a relay ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
	/// Both sides closed their direction.
	Closed,
	/// No byte moved in either direction for the idle limit.
	Idle,
	/// A read from the client or a write to it failed.
	Client,
	/// A read from the destination or a write to it failed.
	Upstream,
}

impl End {
	/// The word a log line carries for this reason.
	pub fn as_str(self) -> &'static str {
		match self {
			End::Closed => "closed",
			End::Idle => "idle",
			End::Client => "client",
			End::Upstream => "upstream",
		}
	}
}

/// What a relay did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Relayed {
	/// Bytes passed from the client to the destination.
	pub up: u64,
	/// Bytes passed from the destination to the client.
	pub down: u64,
	/// Why it ended.
	pub end: End,
}

/// The moment a byte last moved, shared by both directions.
struct Clock {
	start: Instant,
	last_millis: AtomicU64,
}

impl Clock {
	fn new() -> Clock {
		Clock {
			start: Instant::now(),
			last_millis: AtomicU64::new(0),
		}
	}

	fn touch(&self) {
		let now = u64::try_from(self.start.elapsed().as_millis()).unwrap_or(u64::MAX);
		self.last_millis.store(now, Ordering::Relaxed);
	}

	/// What is left of `idle` since the last byte; zero once it is used up.
	fn left(&self, idle: Duration) -> Duration {
		let last = Duration::from_millis(self.last_millis.load(Ordering::Relaxed));
		idle.saturating_sub(self.start.elapsed().saturating_sub(last))
	}
}

/// Which half of a direction failed.
enum Fault {
	Read,
	Write,
}

/// Copies one direction until its reader ends, then closes the writer's direction so the other end sees the end too.
async fn pump<R, W>(mut from: R, mut to: W, clock: &Clock, count: &AtomicU64) -> Result<(), Fault>
where
	R: AsyncRead + Unpin,
	W: AsyncWrite + Unpin,
{
	let mut chunk = vec![0u8; CHUNK];
	loop {
		let read = from.read(&mut chunk).await.map_err(|_| Fault::Read)?;
		if read == 0 {
			let _ = to.shutdown().await;
			return Ok(());
		}
		let mut rest = chunk.get(..read).ok_or(Fault::Read)?;
		// Every part that is taken counts as it is taken: a slow receiver is not a silent one.
		while !rest.is_empty() {
			let taken = to.write(rest).await.map_err(|_| Fault::Write)?;
			if taken == 0 {
				return Err(Fault::Write);
			}
			count.fetch_add(u64::try_from(taken).unwrap_or(u64::MAX), Ordering::Relaxed);
			clock.touch();
			rest = rest.get(taken..).ok_or(Fault::Write)?;
		}
	}
}

/// Returns once no byte has moved for `idle`.
async fn silence(clock: &Clock, idle: Duration) {
	loop {
		let left = clock.left(idle);
		if left.is_zero() {
			return;
		}
		tokio::time::sleep(left).await;
	}
}

/// Passes bytes both ways between `client` and `upstream` until both directions are done, one fails, or no byte moves
/// for `idle`. A side that closes its direction is passed on as a close of that direction only; the other keeps going.
pub async fn relay(client: &mut TcpStream, upstream: &mut TcpStream, idle: Duration) -> Relayed {
	let (client_read, client_write) = client.split();
	let (upstream_read, upstream_write) = upstream.split();
	let clock = Clock::new();
	let up = AtomicU64::new(0);
	let down = AtomicU64::new(0);
	let end = {
		let upward = async {
			pump(client_read, upstream_write, &clock, &up)
				.await
				.map_err(|fault| upward_end(&fault))
		};
		let downward = async {
			pump(upstream_read, client_write, &clock, &down)
				.await
				.map_err(|fault| downward_end(&fault))
		};
		tokio::select! {
			both = async { tokio::try_join!(upward, downward) } => match both {
				Ok(_) => End::Closed,
				Err(end) => end,
			},
			() = silence(&clock, idle) => End::Idle,
		}
	};
	Relayed {
		up: up.load(Ordering::Relaxed),
		down: down.load(Ordering::Relaxed),
		end,
	}
}

/// The client is read and the destination written on the way up.
fn upward_end(fault: &Fault) -> End {
	match fault {
		Fault::Read => End::Client,
		Fault::Write => End::Upstream,
	}
}

/// The destination is read and the client written on the way down.
fn downward_end(fault: &Fault) -> End {
	match fault {
		Fault::Read => End::Upstream,
		Fault::Write => End::Client,
	}
}

#[cfg(test)]
#[path = "relay_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "relay_partial_tests.rs"]
mod partial_tests;
