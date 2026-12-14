//! The two things the server asks of the network beyond its own listeners: the addresses of a name, and a
//! connection to an address. They sit behind a trait so that a test can answer in their place.

use std::future::Future;
use std::io;
use std::net::{IpAddr, SocketAddr, ToSocketAddrs};

use tokio::net::TcpStream;
use tokio::sync::Semaphore;

/// What the server asks of the network.
pub(crate) trait Outside: Send + Sync + 'static {
	/// The addresses `name` resolves to, in the order the resolver gave them and each once.
	fn resolve(&self, name: &str) -> impl Future<Output = io::Result<Vec<IpAddr>>> + Send;

	/// A connection to `to`.
	fn connect(&self, to: SocketAddr) -> impl Future<Output = io::Result<TcpStream>> + Send;

	/// The address the proxy would answer `peer` from. It does not wait.
	fn answers_from(&self, peer: IpAddr) -> io::Result<IpAddr>;
}

/// The most name lookups that run at once. A lookup cannot be stopped once it has started, so one whose client
/// stopped waiting still counts until it ends.
const LOOKUPS: usize = 16;

/// One slot for each lookup that may be running.
static SLOTS: Semaphore = Semaphore::const_new(LOOKUPS);

/// Runs `lookup` on a thread of its own once one of `slots` is free. The slot is kept until the lookup ends, also
/// when the caller has stopped waiting for it; a caller that stops waiting before a slot is free leaves nothing
/// behind.
async fn bounded<F, T>(slots: &'static Semaphore, lookup: F) -> io::Result<T>
where
	F: FnOnce() -> io::Result<T> + Send + 'static,
	T: Send + 'static,
{
	let slot = slots.acquire().await.map_err(io::Error::other)?;
	tokio::task::spawn_blocking(move || {
		let _slot = slot;
		lookup()
	})
	.await
	.map_err(io::Error::other)?
}

/// The real network.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Network;

impl Outside for Network {
	async fn resolve(&self, name: &str) -> io::Result<Vec<IpAddr>> {
		let rooted = rooted(name);
		bounded(&SLOTS, move || {
			let found = (rooted.as_str(), 0).to_socket_addrs()?;
			Ok(unique(found.map(|address| address.ip())))
		})
		.await
	}

	async fn connect(&self, to: SocketAddr) -> io::Result<TcpStream> {
		TcpStream::connect(to).await
	}

	fn answers_from(&self, peer: IpAddr) -> io::Result<IpAddr> {
		crate::serve::probe::answers_from(peer)
	}
}

/// The name with one trailing dot, which tells the resolver that it is complete: no search domain is tried.
pub(crate) fn rooted(name: &str) -> String {
	let mut rooted = String::with_capacity(name.len() + 1);
	rooted.push_str(name.trim_end_matches('.'));
	rooted.push('.');
	rooted
}

/// The addresses in their order, each once.
pub(crate) fn unique(addresses: impl Iterator<Item = IpAddr>) -> Vec<IpAddr> {
	let mut seen: Vec<IpAddr> = Vec::new();
	for address in addresses {
		if !seen.contains(&address) {
			seen.push(address);
		}
	}
	seen
}

#[cfg(test)]
#[path = "outside_tests.rs"]
mod tests;
