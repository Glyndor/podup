//! What the tests of the server share: a network that answers in place of the real one, connected sockets, rules
//! and short limits.

#![allow(dead_code)]

use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use tokio::net::{TcpListener, TcpStream};

use crate::rules::Rules;
use crate::serve::outside::Outside;
use crate::serve::Limits;

/// A network made of a table: names with the addresses they resolve to, and addresses with the loopback listener
/// that stands for them. Nothing leaves the machine.
#[derive(Default)]
pub(crate) struct Fake {
	names: HashMap<String, Vec<IpAddr>>,
	routes: HashMap<SocketAddr, SocketAddr>,
	slow_lookup: Option<Duration>,
	slow_connect: Option<Duration>,
	lookups: AtomicUsize,
	tried: Mutex<Vec<SocketAddr>>,
	back: Option<Option<IpAddr>>,
}

impl Fake {
	/// Adds a name and the addresses it resolves to.
	pub(crate) fn name(mut self, name: &str, addresses: &[&str]) -> Fake {
		let parsed: Vec<IpAddr> = addresses
			.iter()
			.map(|text| text.parse().expect("the test address parses"))
			.collect();
		self.names.insert(name.to_string(), parsed);
		self
	}

	/// Routes connections to `public` to the listener `listener`.
	pub(crate) fn route(mut self, public: &str, listener: SocketAddr) -> Fake {
		let public: SocketAddr = public.parse().expect("the test socket address parses");
		self.routes.insert(public, listener);
		self
	}

	/// Makes every lookup wait for `wait` before it answers.
	pub(crate) fn slow_lookup(mut self, wait: Duration) -> Fake {
		self.slow_lookup = Some(wait);
		self
	}

	/// Makes every connection attempt wait for `wait` before it answers.
	pub(crate) fn slow_connect(mut self, wait: Duration) -> Fake {
		self.slow_connect = Some(wait);
		self
	}

	/// Answers every client from `address`.
	pub(crate) fn answers_from(mut self, address: &str) -> Fake {
		let address: IpAddr = address.parse().expect("the test address parses");
		self.back = Some(Some(address));
		self
	}

	/// Fails the question of the address to answer from, for every client.
	pub(crate) fn no_way_back(mut self) -> Fake {
		self.back = Some(None);
		self
	}

	/// How many times the name lookup was asked.
	pub(crate) fn lookups(&self) -> usize {
		self.lookups.load(Ordering::SeqCst)
	}

	/// Every address a connection was asked for, in order.
	pub(crate) fn tried(&self) -> Vec<SocketAddr> {
		self.tried
			.lock()
			.expect("the tried list is not poisoned")
			.clone()
	}
}

impl Outside for Fake {
	async fn resolve(&self, name: &str) -> io::Result<Vec<IpAddr>> {
		self.lookups.fetch_add(1, Ordering::SeqCst);
		if let Some(wait) = self.slow_lookup {
			tokio::time::sleep(wait).await;
		}
		self.names
			.get(name)
			.cloned()
			.ok_or_else(|| io::ErrorKind::NotFound.into())
	}

	async fn connect(&self, to: SocketAddr) -> io::Result<TcpStream> {
		if let Ok(mut tried) = self.tried.lock() {
			tried.push(to);
		}
		if let Some(wait) = self.slow_connect {
			tokio::time::sleep(wait).await;
		}
		match self.routes.get(&to) {
			Some(listener) => TcpStream::connect(*listener).await,
			None => Err(io::ErrorKind::ConnectionRefused.into()),
		}
	}

	fn answers_from(&self, _peer: IpAddr) -> io::Result<IpAddr> {
		match self.back {
			None => Ok(IpAddr::from([127, 0, 0, 1])),
			Some(Some(address)) => Ok(address),
			Some(None) => Err(io::ErrorKind::NetworkUnreachable.into()),
		}
	}
}

/// Two connected sockets: the connecting end first, the accepted end second.
pub(crate) async fn pair() -> (TcpStream, TcpStream) {
	let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
	let addr = listener.local_addr().unwrap();
	let connecting = TcpStream::connect(addr).await.unwrap();
	let (accepted, _) = listener.accept().await.unwrap();
	(connecting, accepted)
}

/// A listener on the loopback address, with the address it got.
pub(crate) async fn listener() -> (TcpListener, SocketAddr) {
	let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
	let addr = listener.local_addr().unwrap();
	(listener, addr)
}

/// Rules with the given body after a fixed header.
pub(crate) fn rules(body: &str) -> Rules {
	Rules::parse(&format!("podup-egress 1\nlisten 3128\n{body}"))
		.expect("the rules of the test parse")
}

/// Short limits, so that a test that waits for a deadline does not wait long.
pub(crate) fn quick() -> Limits {
	Limits {
		head: Duration::from_millis(300),
		lookup: Duration::from_millis(200),
		connect: Duration::from_millis(300),
		idle: Duration::from_millis(500),
		drain: Duration::from_millis(300),
		connections: 4,
	}
}
