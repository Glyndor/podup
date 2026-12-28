//! The door: the limits applied before a byte is read, a task for each connection, and the drain at the end.

use std::future::Future;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use podup_wire::sink::now_secs;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use tokio::time::{sleep, timeout, Instant};

use super::answer::refuse;
use super::{conn, Shared};
use crate::flow::event::{self, Seen};
use crate::Refusal;

/// How long the loop rests after the system refused to hand it a connection.
const REST: Duration = Duration::from_millis(50);

/// How long open connections get when the filter stops.
const DRAIN: Duration = Duration::from_secs(5);

/// How many refused connections are being answered at once; past that they are closed unanswered.
const ANSWERING: usize = 64;

/// Answers a connection that is not let in, without waiting on it here.
fn turn_away(
	shared: &Shared,
	open: &mut JoinSet<()>,
	busy: &Arc<Semaphore>,
	mut client: TcpStream,
	seen: &Seen,
	refusal: Refusal,
) {
	let Refusal { rule, status } = refusal;
	shared.log(event::refused(
		now_secs(),
		&rule,
		status,
		&shared.policy,
		seen,
	));
	if let Ok(seat) = Arc::clone(busy).try_acquire_owned() {
		open.spawn(async move {
			refuse(&mut client, status).await;
			drop(seat);
		});
	}
}

/// Decides over one accepted connection.
fn greet(
	shared: &Arc<Shared>,
	open: &mut JoinSet<()>,
	busy: &Arc<Semaphore>,
	mut client: TcpStream,
	peer: SocketAddr,
) {
	let now = Instant::now();
	let address = peer.ip().to_canonical();
	let seen = Seen {
		client: address.to_string(),
		..Seen::default()
	};
	if !shared.sink.healthy() {
		let refusal = Refusal::new("log.unavailable", 503);
		return turn_away(shared, open, busy, client, &seen, refusal);
	}
	// The door takes seats only. Rates are charged in `conn::serve`, once a head has been read. The client's seat is taken
	// first, so a client over its own limit never takes a shared seat, not even for a moment.
	// A declared proxy speaks for many clients; its requests take their seat once their head names one.
	let proxy = shared
		.policy
		.trusted
		.iter()
		.any(|net| net.contains(address));
	let client_seat = if proxy {
		None
	} else {
		match shared.clients.take_seat(address, now) {
			Ok(seat) => Some(seat),
			Err(refusal) => return turn_away(shared, open, busy, client, &seen, refusal),
		}
	};
	let seat = match shared.gate.take_seat() {
		Ok(seat) => seat,
		Err(refusal) => return turn_away(shared, open, busy, client, &seen, refusal),
	};
	let shared = Arc::clone(shared);
	open.spawn(async move {
		conn::serve(&shared, &mut client, peer.ip()).await;
		drop((seat, client_seat));
	});
}

/// Accepts until `stop` completes, then waits for the open connections, no longer than `DRAIN`. The answer is how
/// many were cut.
pub(crate) async fn serve(
	shared: Arc<Shared>,
	listener: TcpListener,
	stop: impl Future<Output = ()>,
) -> usize {
	let mut open = JoinSet::new();
	let busy = Arc::new(Semaphore::new(ANSWERING));
	tokio::pin!(stop);
	loop {
		tokio::select! {
			biased;
			() = &mut stop => break,
			Some(_) = open.join_next(), if !open.is_empty() => {}
			accepted = listener.accept() => match accepted {
				Ok((client, peer)) => greet(&shared, &mut open, &busy, client, peer),
				Err(_) => sleep(REST).await,
			},
		}
	}
	drop(listener);
	let drained = timeout(DRAIN, async { while open.join_next().await.is_some() {} })
		.await
		.is_ok();
	if drained {
		0
	} else {
		open.len()
	}
}

#[cfg(test)]
#[path = "listen_tests.rs"]
mod tests;
