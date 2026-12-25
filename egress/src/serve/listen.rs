//! The doors of the proxy. Each listener hands its connections to a task of their own, except the ones that arrived
//! from the outside or that found the proxy full, which are closed at once. A connection that ends on its own leaves
//! one log line; the ones cut when the proxy stops are counted by `serve`.

use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{watch, Semaphore};
use tokio::task::JoinSet;
use tokio::time::{sleep, timeout, Instant};

use crate::log::Line;
use crate::rules::{FixedForward, Forward};
use crate::serve::conn::{self, Shared};
use crate::serve::outside::Outside;
use crate::serve::probe::outside;
use crate::serve::sink::{now_secs, Sink};

/// How long an accept loop rests after the system refused to hand it a connection.
const REST: Duration = Duration::from_millis(50);

/// What a listener leads to.
#[derive(Debug, Clone)]
pub(crate) enum Door {
	/// The proxy port: the client says where it wants to go.
	Proxy,
	/// The port of a forward: the rule says where it goes.
	Forward(Forward),
	/// The port of a fixed forward: the rule names the addresses it goes to.
	Fixed(FixedForward),
}

/// What every door of one proxy shares.
pub(crate) struct Doors<O> {
	/// What every connection shares.
	pub(crate) shared: Shared<O>,
	/// The address the proxy leaves from.
	pub(crate) outbound: IpAddr,
	/// Where log lines go.
	pub(crate) sink: Sink,
	/// One seat for each connection that may be served at once.
	room: Arc<Semaphore>,
}

impl<O: Outside> Doors<O> {
	/// The doors of a proxy with room for `shared.limits.connections` connections.
	pub(crate) fn new(shared: Shared<O>, outbound: IpAddr, sink: Sink) -> Arc<Doors<O>> {
		let room = Arc::new(Semaphore::new(shared.limits.connections));
		Arc::new(Doors {
			shared,
			outbound,
			sink,
			room,
		})
	}

	/// How many connections are being served now.
	pub(crate) fn open(&self) -> usize {
		self.shared
			.limits
			.connections
			.saturating_sub(self.room.available_permits())
	}
}

/// The log line of a connection that was closed at the door.
fn turned_away(client: IpAddr, reason: &str) -> String {
	Line::new(now_secs())
		.text("event", "refused")
		.text("client", &client.to_canonical().to_string())
		.text("reason", reason)
		.finish()
}

/// Decides over one accepted connection, without waiting on it: turned away, or given a task of its own in `open`.
fn greet<O: Outside>(
	doors: &Arc<Doors<O>>,
	open: &mut JoinSet<()>,
	mut client: TcpStream,
	peer: SocketAddr,
	door: &Door,
) {
	let back = doors.shared.outside.answers_from(peer.ip());
	let turned = match client.local_addr() {
		Ok(local) => outside(peer.ip(), local.ip(), doors.outbound, &back),
		Err(_) => true,
	};
	if turned {
		doors.sink.send(turned_away(peer.ip(), "outside"));
		return;
	}
	let Ok(seat) = Arc::clone(&doors.room).try_acquire_owned() else {
		doors.sink.send(turned_away(peer.ip(), "busy"));
		return;
	};
	let doors = Arc::clone(doors);
	let door = door.clone();
	open.spawn(async move {
		let started = Instant::now();
		let outcome = match &door {
			Door::Proxy => conn::proxy(&doors.shared, &mut client).await,
			Door::Forward(rule) => conn::forward(&doors.shared, &mut client, rule).await,
			Door::Fixed(rule) => conn::fixed(&doors.shared, &mut client, rule).await,
		};
		doors
			.sink
			.send(outcome.line(now_secs(), peer.ip(), started.elapsed().as_secs()));
		drop(seat);
	});
}

/// Accepts on `listener` until `closed` says the proxy is stopping, then closes the listener and hands back the
/// connections still open. The connections belong to this task: when it is stopped, so are they.
async fn accept<O: Outside>(
	doors: Arc<Doors<O>>,
	listener: TcpListener,
	door: Door,
	mut closed: watch::Receiver<bool>,
) -> JoinSet<()> {
	let mut open = JoinSet::new();
	loop {
		tokio::select! {
			// In this order: a stop is seen before one more connection is taken, and a connection that ended is
			// forgotten before a new one is taken, so the set holds only the open ones.
			biased;
			_ = closed.changed() => break,
			Some(_) = open.join_next(), if !open.is_empty() => {}
			accepted = listener.accept() => match accepted {
				Ok((client, peer)) => greet(&doors, &mut open, client, peer, &door),
				Err(_) => sleep(REST).await,
			},
		}
	}
	drop(listener);
	open
}

/// Serves on every listener until `stop` completes, then closes the listeners and waits for the open connections,
/// no longer than `limits.drain`. The connections still open after that are cut; their number is the answer, zero
/// when every one ended on its own. Dropping this future closes the listeners and cuts every connection.
pub(crate) async fn serve<O: Outside>(
	doors: Arc<Doors<O>>,
	listeners: Vec<(TcpListener, Door)>,
	stop: impl Future<Output = ()>,
) -> usize {
	let (close, closed) = watch::channel(false);
	let mut accepting = JoinSet::new();
	for (listener, door) in listeners {
		accepting.spawn(accept(Arc::clone(&doors), listener, door, closed.clone()));
	}
	drop(closed);
	stop.await;
	let _ = close.send(true);
	let mut open = Vec::new();
	while let Some(ended) = accepting.join_next().await {
		if let Ok(connections) = ended {
			open.push(connections);
		}
	}
	let wait = doors.shared.limits.drain;
	let drained = timeout(wait, async {
		for connections in &mut open {
			while connections.join_next().await.is_some() {}
		}
	})
	.await
	.is_ok();
	// Dropping the sets stops the connections that did not end in time.
	if drained {
		0
	} else {
		doors.open()
	}
}

#[cfg(test)]
#[path = "listen_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "listen_stop_tests.rs"]
mod stop_tests;
