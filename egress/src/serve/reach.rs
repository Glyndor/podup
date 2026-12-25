//! From a destination a rule allows to an open connection. The name is looked up once, every address it gave is
//! judged, and only an address that passed is connected to: what was judged is what is used.

use std::net::{IpAddr, SocketAddr};

use tokio::net::TcpStream;
use tokio::time::timeout;

use crate::address::{admit, Denied, Refused};
use crate::rules::Host;
use crate::serve::outside::Outside;
use crate::serve::Limits;

/// Why no connection was opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unreached {
	/// The lookup failed.
	Lookup,
	/// The lookup did not answer in time.
	LookupTimeout,
	/// The name has no address.
	NoAddress,
	/// An address of the destination is one the proxy does not connect to.
	Address(Refused),
	/// No address accepted the connection.
	Connect,
	/// No address accepted the connection in time.
	ConnectTimeout,
}

impl Unreached {
	/// The word a log line carries for this reason.
	pub(crate) fn reason(self) -> &'static str {
		match self {
			Unreached::Lookup => "lookup",
			Unreached::LookupTimeout => "lookup_timeout",
			Unreached::NoAddress => "no_address",
			Unreached::Address(refused) => refused.as_str(),
			Unreached::Connect => "connect",
			Unreached::ConnectTimeout => "connect_timeout",
		}
	}

	/// The status an HTTP client is answered with.
	pub(crate) fn status(self) -> u16 {
		match self {
			Unreached::Address(_) => 403,
			Unreached::Lookup | Unreached::NoAddress | Unreached::Connect => 502,
			Unreached::LookupTimeout | Unreached::ConnectTimeout => 504,
		}
	}

	/// Whether the proxy refused the destination, as opposed to failing to reach it.
	pub(crate) fn denied(self) -> bool {
		matches!(self, Unreached::Address(_))
	}
}

/// Opens a connection to `host` on `port`, and says which address it reached. `private` is what the matching rule
/// says about private addresses.
pub(crate) async fn reach<O: Outside>(
	outside: &O,
	limits: &Limits,
	host: &Host,
	port: u16,
	private: bool,
) -> Result<(TcpStream, IpAddr), Unreached> {
	let resolved = match host {
		Host::Address(address) => vec![*address],
		Host::Name(name) => match timeout(limits.lookup, outside.resolve(name)).await {
			Err(_) => return Err(Unreached::LookupTimeout),
			Ok(Err(_)) => return Err(Unreached::Lookup),
			Ok(Ok(found)) => found,
		},
	};
	reach_addresses(outside, limits, &resolved, port, private).await
}

/// Connects to the first of `addresses` that answers on `port`, after the same
/// admission a name gets. A fixed forward comes here without any lookup.
pub(crate) async fn reach_addresses<O: Outside>(
	outside: &O,
	limits: &Limits,
	addresses: &[IpAddr],
	port: u16,
	private: bool,
) -> Result<(TcpStream, IpAddr), Unreached> {
	let admitted = admit(addresses, private).map_err(|denied| match denied {
		Denied::Empty => Unreached::NoAddress,
		Denied::Address(refused) => Unreached::Address(refused),
	})?;
	let first_to_answer = async {
		for address in admitted {
			if let Ok(stream) = outside.connect(SocketAddr::new(address, port)).await {
				return Some((stream, address));
			}
		}
		None
	};
	match timeout(limits.connect, first_to_answer).await {
		Err(_) => Err(Unreached::ConnectTimeout),
		Ok(None) => Err(Unreached::Connect),
		Ok(Some(reached)) => Ok(reached),
	}
}

#[cfg(test)]
#[path = "reach_tests.rs"]
mod tests;
