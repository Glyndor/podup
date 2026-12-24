//! The server: its listeners, one task for each connection, and the limits every wait is held to.

pub(crate) mod conn;
pub(crate) mod listen;
pub(crate) mod outside;
pub(crate) mod probe;
pub(crate) mod reach;
pub mod relay;
pub mod sink;
#[cfg(test)]
pub(crate) mod testkit;

use std::future::Future;
use std::io::{self, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use tokio::net::TcpListener;
use tokio::runtime::Builder;

use crate::log::Line;
use crate::rules::Rules;
use crate::serve::conn::Shared;
use crate::serve::listen::{Door, Doors};
use crate::serve::outside::{Network, Outside};
use crate::serve::sink::{now_secs, Sink};

/// How long the runtime may take to stop once serving ended.
const SHUTDOWN: Duration = Duration::from_secs(1);
/// How often the end of the log writer is looked for while the proxy stops.
const PAUSE: Duration = Duration::from_millis(5);
/// The most threads that look names up at once.
const LOOKUP_THREADS: usize = 16;

/// How long each wait may last, and how many connections are served at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
	/// Reading the head of a request.
	pub head: Duration,
	/// Looking a name up.
	pub lookup: Duration,
	/// Connecting to the destination, over every address that is tried.
	pub connect: Duration,
	/// A connection with no byte in either direction.
	pub idle: Duration,
	/// What open connections get to finish once the proxy is told to stop.
	pub drain: Duration,
	/// Connections served at once. One more is closed as it arrives.
	pub connections: usize,
}

impl Limits {
	/// The limits of a proxy whose rules allow `idle_secs` seconds of silence on a connection.
	pub fn new(idle_secs: u64) -> Limits {
		Limits {
			head: Duration::from_secs(10),
			lookup: Duration::from_secs(5),
			connect: Duration::from_secs(10),
			idle: Duration::from_secs(idle_secs),
			drain: Duration::from_secs(5),
			connections: 256,
		}
	}
}

/// What `run` decides before it serves, so that a test can decide otherwise.
pub(crate) struct Setup<O> {
	/// The network.
	pub(crate) outside: O,
	/// The address the proxy leaves from.
	pub(crate) outbound: IpAddr,
	/// The limits every wait is held to.
	pub(crate) limits: Limits,
	/// The address every listener is bound on. The proxy serves IPv4 clients only.
	pub(crate) bind: IpAddr,
}

/// Runs the proxy `rules` describe until the process is told to stop, and writes its log lines to `out`.
///
/// # Errors
///
/// When the proxy cannot start: it could not learn which of its addresses faces the outside, a port could not be
/// bound, or the stop signals could not be watched.
pub fn run<W: Write + Send + 'static>(rules: Rules, out: W) -> io::Result<()> {
	let setup = Setup {
		outside: Network,
		outbound: probe::outbound()?,
		limits: Limits::new(rules.idle_secs()),
		bind: IpAddr::V4(Ipv4Addr::UNSPECIFIED),
	};
	run_with(rules, out, setup, stopped)
}

/// `run` with everything it decides given by the caller. `stop` is called inside the runtime and gives the future
/// that ends the serving.
pub(crate) fn run_with<O, W, S>(
	rules: Rules,
	out: W,
	setup: Setup<O>,
	stop: impl FnOnce() -> io::Result<S>,
) -> io::Result<()>
where
	O: Outside,
	W: Write + Send + 'static,
	S: Future<Output = ()>,
{
	let runtime = Builder::new_current_thread()
		.enable_io()
		.enable_time()
		.max_blocking_threads(LOOKUP_THREADS)
		.build()?;
	let (sink, writer) = Sink::to(out);
	let served = runtime.block_on(hold(rules, setup, sink, stop));
	// Stopping the runtime drops every task, and with the tasks every handle on the log: the writer ends once it has
	// written what is queued.
	runtime.shutdown_timeout(SHUTDOWN);
	// A log nobody reads must not keep the process from ending: the writer gets `SHUTDOWN` to write what is queued.
	let waiting = std::time::Instant::now();
	while !writer.is_finished() && waiting.elapsed() < SHUTDOWN {
		std::thread::sleep(PAUSE);
	}
	if writer.is_finished() {
		let _ = writer.join();
	}
	served
}

/// Binds, serves until told to stop, and says in the log when it started and how it ended.
async fn hold<O, S>(
	rules: Rules,
	setup: Setup<O>,
	sink: Sink,
	stop: impl FnOnce() -> io::Result<S>,
) -> io::Result<()>
where
	O: Outside,
	S: Future<Output = ()>,
{
	let stop = stop()?;
	let mut listeners = vec![(
		TcpListener::bind(SocketAddr::new(setup.bind, rules.listen())).await?,
		Door::Proxy,
	)];
	for forward in rules.forwards() {
		let listener = TcpListener::bind(SocketAddr::new(setup.bind, forward.listen)).await?;
		listeners.push((listener, Door::Forward(forward.clone())));
	}
	for fixed in rules.fixed_forwards() {
		let listener = TcpListener::bind(SocketAddr::new(setup.bind, fixed.listen)).await?;
		listeners.push((listener, Door::Fixed(fixed.clone())));
	}
	let doors = u64::try_from(listeners.len()).unwrap_or(u64::MAX);
	let shared = Shared {
		rules,
		outside: setup.outside,
		limits: setup.limits,
	};
	let all = Doors::new(shared, setup.outbound, sink.clone());
	sink.send(
		Line::new(now_secs())
			.text("event", "listening")
			.number("doors", doors)
			.finish(),
	);
	let cut = listen::serve(Arc::clone(&all), listeners, stop).await;
	let open = u64::try_from(cut).unwrap_or(u64::MAX);
	sink.send(
		Line::new(now_secs())
			.text("event", "stopped")
			.number("open", open)
			.finish(),
	);
	Ok(())
}

/// Ends when the process is told to stop.
#[cfg(unix)]
fn stopped() -> io::Result<impl Future<Output = ()>> {
	use tokio::signal::unix::{signal, SignalKind};
	let mut terminate = signal(SignalKind::terminate())?;
	let mut interrupt = signal(SignalKind::interrupt())?;
	Ok(async move {
		tokio::select! {
			_ = terminate.recv() => {}
			_ = interrupt.recv() => {}
		}
	})
}

/// Ends when the process is told to stop.
#[cfg(not(unix))]
fn stopped() -> io::Result<impl Future<Output = ()>> {
	Ok(async {
		let _ = tokio::signal::ctrl_c().await;
	})
}

#[cfg(test)]
#[path = "run_tests.rs"]
mod tests;
