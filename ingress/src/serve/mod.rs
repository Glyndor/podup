//! The server: accept, read a head, judge it, pass it on or refuse it.

mod answer;
mod conn;
mod forward;
mod listen;
mod resolve;
mod upgrade;

use std::io::{self, Write};
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use podup_wire::sink::{now_secs, Mode, Sink};
use podup_wire::stop::stopped;
use tokio::net::TcpListener;
use tokio::runtime::Builder;

use crate::flow::clients::Clients;
use crate::flow::event;
use crate::flow::gate::Gate;
use crate::policy::{LogFailure, Policy};

/// How long the runtime and the log writer get to finish.
const SHUTDOWN: Duration = Duration::from_secs(2);

/// How long to wait between two looks at the log writer.
const PAUSE: Duration = Duration::from_millis(10);

/// What every connection shares.
pub(crate) struct Shared {
	/// The policy.
	pub(crate) policy: Policy,
	/// The limits on all requests.
	pub(crate) gate: Gate,
	/// The limits per client.
	pub(crate) clients: Clients,
	/// Where log lines go.
	pub(crate) sink: Sink,
	/// The upstream's name, resolved at most once at a time.
	pub(crate) resolver: resolve::Resolver,
}

impl Shared {
	/// The state of a filter that applies `policy` and logs to `sink`.
	pub(crate) fn new(policy: Policy, sink: Sink) -> Arc<Shared> {
		let gate = Gate::new(&policy.limits);
		let clients = Clients::new(&policy.limits, policy.table_full);
		Arc::new(Shared {
			policy,
			gate,
			clients,
			sink,
			resolver: resolve::Resolver::system(),
		})
	}

	/// Queues a line, if there is one.
	pub(crate) fn log(&self, line: Option<String>) {
		if let Some(line) = line {
			self.sink.send(line);
		}
	}
}

/// Serves `policy` until the process is told to stop, and writes its log lines to `out`. A log that is stuck, nobody
/// reading it, never holds the stop: the process exits 0 after `SHUTDOWN` even when the `stopped` line cannot be written.
///
/// # Errors
///
/// When the port cannot be bound or the stop signals cannot be watched.
pub fn run<W: Write + Send + 'static>(policy: Policy, out: W) -> io::Result<()> {
	let runtime = Builder::new_current_thread()
		.enable_io()
		.enable_time()
		.max_blocking_threads(8)
		.build()?;
	let mode = match policy.log_failure {
		LogFailure::Drop => Mode::Drop,
		LogFailure::Stop => Mode::Stop,
	};
	let (sink, writer) = Sink::to_mode(out, mode);
	let served = runtime.block_on(hold(policy, sink));
	runtime.shutdown_timeout(SHUTDOWN);
	// A log nobody reads must not keep the process from ending.
	let waiting = std::time::Instant::now();
	while !writer.is_finished() && waiting.elapsed() < SHUTDOWN {
		std::thread::sleep(PAUSE);
	}
	if writer.is_finished() {
		let _ = writer.join();
	}
	served
}

async fn hold(policy: Policy, sink: Sink) -> io::Result<()> {
	let stop = stopped()?;
	let address = SocketAddr::new(Ipv4Addr::UNSPECIFIED.into(), policy.listen);
	let listener = TcpListener::bind(address).await?;
	let shared = Shared::new(policy, sink);
	shared.log(event::listening(now_secs(), &shared.policy));
	let cut = listen::serve(Arc::clone(&shared), listener, stop).await;
	let open = u64::try_from(cut).unwrap_or(u64::MAX);
	shared.log(event::stopped(now_secs(), open, &shared.policy));
	Ok(())
}

/// What the tests of the server share.
#[cfg(test)]
pub(crate) mod testkit {
	use std::net::{Ipv4Addr, SocketAddr};
	use std::sync::Arc;

	use podup_wire::host::Host;
	use podup_wire::sink::{Mode, Sink};
	use tokio::net::{TcpListener, TcpStream};

	use super::Shared;
	use crate::request::testkit::policy;

	/// Two ends of one loopback connection, and the address of the first.
	pub(crate) async fn pair() -> (TcpStream, TcpStream, SocketAddr) {
		let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
		let address = listener.local_addr().unwrap();
		let near = TcpStream::connect(address).await.unwrap();
		let (far, peer) = listener.accept().await.unwrap();
		(near, far, peer)
	}

	/// The state of a filter whose upstream is `port` on the loopback.
	pub(crate) fn shared(extra: &str, port: u16) -> Arc<Shared> {
		let mut policy = policy(extra);
		policy.upstream = (Host::Address(Ipv4Addr::LOCALHOST.into()), port);
		let (sink, _writer) = Sink::to_mode(std::io::sink(), Mode::Drop);
		Shared::new(policy, sink)
	}
}
