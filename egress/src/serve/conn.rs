//! One connection of a client, from its first byte to its last: read what it asks for, ask the rules, reach the
//! destination, pass the bytes. What happened comes back as an `Outcome` for the log.

use std::net::IpAddr;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;

use crate::head::{self, HeadError, Kind, Request, MAX_HEAD};
use crate::log::Line;
use crate::rules::{FixedForward, Forward, Host, Rules};
use crate::serve::outside::Outside;
use crate::serve::reach::{reach, reach_addresses};
use crate::serve::relay::relay;
use crate::serve::Limits;

/// What a client that asked for a tunnel is told once the tunnel is open.
const ESTABLISHED: &[u8] = b"HTTP/1.1 200 Connection established\r\n\r\n";

/// What every connection of one proxy shares.
pub(crate) struct Shared<O> {
	/// The rules of the proxy.
	pub(crate) rules: Rules,
	/// The network.
	pub(crate) outside: O,
	/// The limits every wait is held to.
	pub(crate) limits: Limits,
}

/// What happened on one connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Outcome {
	/// `connect`, `http`, `forward`, or `none` when no request was read.
	pub(crate) event: &'static str,
	/// The destination host, empty when no request was read.
	pub(crate) host: String,
	/// The destination port, zero when no request was read.
	pub(crate) port: u16,
	/// `allowed`, `denied` (the proxy refused) or `failed` (it could not be done).
	pub(crate) verdict: &'static str,
	/// Why: how an allowed connection ended, or what refused or failed it.
	pub(crate) reason: &'static str,
	/// The address that was connected to.
	pub(crate) address: Option<IpAddr>,
	/// Bytes passed from the client to the destination, after the head.
	pub(crate) up: u64,
	/// Bytes passed from the destination to the client.
	pub(crate) down: u64,
}

impl Outcome {
	/// A connection that ended before a request was read.
	fn before_request(reason: &'static str) -> Outcome {
		Outcome {
			event: "none",
			host: String::new(),
			port: 0,
			verdict: "failed",
			reason,
			address: None,
			up: 0,
			down: 0,
		}
	}

	/// A request that was read, refused by the rules until something says otherwise.
	fn of(event: &'static str, host: &Host, port: u16) -> Outcome {
		let host = match host {
			Host::Name(name) => name.clone(),
			Host::Address(address) => address.to_string(),
		};
		Outcome {
			event,
			host,
			port,
			verdict: "denied",
			reason: "rule",
			address: None,
			up: 0,
			down: 0,
		}
	}

	/// The log line of this outcome, for a client at `client`, written at `now` after `secs` seconds.
	pub(crate) fn line(&self, now: u64, client: IpAddr, secs: u64) -> String {
		let mut line = Line::new(now)
			.text("event", self.event)
			.text("client", &client.to_canonical().to_string())
			.text("host", &self.host)
			.number("port", u64::from(self.port))
			.text("verdict", self.verdict)
			.text("reason", self.reason);
		if let Some(address) = self.address {
			line = line.text("address", &address.to_string());
		}
		line.number("up", self.up)
			.number("down", self.down)
			.number("secs", secs)
			.finish()
	}
}

/// Why no request was read.
enum NoRequest {
	/// The client closed, or reading failed.
	Closed,
	/// The head did not arrive in time.
	Late,
	/// The head is not one the proxy takes.
	Refused(HeadError),
}

/// Reads the head of the request, and gives back the bytes that came after it. `wait` covers the whole head.
async fn read_request(
	client: &mut TcpStream,
	wait: Duration,
) -> Result<(Request, Vec<u8>), NoRequest> {
	let reading = async {
		let mut buffer = vec![0u8; MAX_HEAD];
		let mut filled = 0usize;
		loop {
			let space = buffer.get_mut(filled..).unwrap_or_default();
			if space.is_empty() {
				return Err(NoRequest::Refused(HeadError::TooLarge));
			}
			let read = client.read(space).await.map_err(|_| NoRequest::Closed)?;
			if read == 0 {
				return Err(NoRequest::Closed);
			}
			filled += read;
			let seen = buffer.get(..filled).unwrap_or_default();
			match head::parse(seen) {
				Err(refused) => return Err(NoRequest::Refused(refused)),
				Ok(Some(request)) => {
					let rest = seen.get(request.consumed..).unwrap_or_default().to_vec();
					return Ok((request, rest));
				}
				Ok(None) => {}
			}
		}
	};
	timeout(wait, reading).await.unwrap_or(Err(NoRequest::Late))
}

/// Answers an HTTP status with no body and closes the direction, without waiting past `wait`.
async fn answer(client: &mut TcpStream, status: u16, wait: Duration) {
	let text = match status {
		400 => "Bad Request",
		403 => "Forbidden",
		408 => "Request Timeout",
		431 => "Request Header Fields Too Large",
		502 => "Bad Gateway",
		_ => "Gateway Timeout",
	};
	let reply =
		format!("HTTP/1.1 {status} {text}\r\nConnection: close\r\nContent-Length: 0\r\n\r\n");
	let _ = timeout(wait, async {
		let _ = client.write_all(reply.as_bytes()).await;
		let _ = client.shutdown().await;
	})
	.await;
}

/// Serves a connection that arrived on the proxy port.
pub(crate) async fn proxy<O: Outside>(shared: &Shared<O>, client: &mut TcpStream) -> Outcome {
	let limits = &shared.limits;
	let (request, rest) = match read_request(client, limits.head).await {
		Ok(read) => read,
		Err(NoRequest::Closed) => return Outcome::before_request("closed"),
		Err(NoRequest::Late) => {
			answer(client, 408, limits.head).await;
			return Outcome::before_request("head_timeout");
		}
		Err(NoRequest::Refused(refused)) => {
			let status = if refused == HeadError::TooLarge {
				431
			} else {
				400
			};
			answer(client, status, limits.head).await;
			return Outcome::before_request(refused.as_str());
		}
	};
	let event = match request.kind {
		Kind::Connect => "connect",
		Kind::Http => "http",
	};
	let mut outcome = Outcome::of(event, &request.host, request.port);
	let Some(permit) = shared.rules.permits(&request.host, request.port) else {
		answer(client, 403, limits.head).await;
		return outcome;
	};
	let (mut upstream, address) = match reach(
		&shared.outside,
		limits,
		&request.host,
		request.port,
		permit.private,
	)
	.await
	{
		Ok(reached) => reached,
		Err(unreached) => {
			answer(client, unreached.status(), limits.head).await;
			outcome.verdict = if unreached.denied() {
				"denied"
			} else {
				"failed"
			};
			outcome.reason = unreached.reason();
			return outcome;
		}
	};
	outcome.address = Some(address);
	let opening = async {
		if request.kind == Kind::Connect {
			client.write_all(ESTABLISHED).await.map_err(|_| "client")?;
		} else {
			upstream
				.write_all(&request.upstream)
				.await
				.map_err(|_| "upstream")?;
		}
		upstream.write_all(&rest).await.map_err(|_| "upstream")
	};
	match timeout(limits.connect, opening).await {
		Ok(Ok(())) => {}
		Ok(Err(side)) => return failed(outcome, side),
		Err(_) => return failed(outcome, "opening_timeout"),
	}
	pass(outcome, client, &mut upstream, rest.len(), limits.idle).await
}

/// Serves a connection that arrived on the port of a fixed forward. The
/// addresses come from the rules; nothing is resolved here, and a private
/// address is refused unless the line is marked private.
pub(crate) async fn fixed<O: Outside>(
	shared: &Shared<O>,
	client: &mut TcpStream,
	rule: &FixedForward,
) -> Outcome {
	let host = Host::Name(rule.name.clone());
	let mut outcome = Outcome::of("fixed", &host, rule.port);
	match reach_addresses(
		&shared.outside,
		&shared.limits,
		&rule.addresses,
		rule.port,
		rule.private,
	)
	.await
	{
		Ok((mut upstream, address)) => {
			outcome.address = Some(address);
			pass(outcome, client, &mut upstream, 0, shared.limits.idle).await
		}
		Err(unreached) => {
			outcome.verdict = if unreached.denied() {
				"denied"
			} else {
				"failed"
			};
			outcome.reason = unreached.reason();
			outcome
		}
	}
}

/// Serves a connection that arrived on the port of a forward. A private address is refused unless the line is marked
/// private.
pub(crate) async fn forward<O: Outside>(
	shared: &Shared<O>,
	client: &mut TcpStream,
	rule: &Forward,
) -> Outcome {
	let mut outcome = Outcome::of("forward", &rule.host, rule.port);
	match reach(
		&shared.outside,
		&shared.limits,
		&rule.host,
		rule.port,
		rule.private,
	)
	.await
	{
		Ok((mut upstream, address)) => {
			outcome.address = Some(address);
			pass(outcome, client, &mut upstream, 0, shared.limits.idle).await
		}
		Err(unreached) => {
			outcome.verdict = if unreached.denied() {
				"denied"
			} else {
				"failed"
			};
			outcome.reason = unreached.reason();
			outcome
		}
	}
}

/// The outcome of a connection that reached its destination and then could not start.
fn failed(mut outcome: Outcome, reason: &'static str) -> Outcome {
	outcome.verdict = "failed";
	outcome.reason = reason;
	outcome
}

/// Passes the bytes until the connection ends, and fills in how it went. `sent` is what already went up.
async fn pass(
	mut outcome: Outcome,
	client: &mut TcpStream,
	upstream: &mut TcpStream,
	sent: usize,
	idle: Duration,
) -> Outcome {
	let relayed = relay(client, upstream, idle).await;
	outcome.verdict = "allowed";
	outcome.reason = relayed.end.as_str();
	outcome.up = relayed
		.up
		.saturating_add(u64::try_from(sent).unwrap_or(u64::MAX));
	outcome.down = relayed.down;
	outcome
}

#[cfg(test)]
#[path = "conn_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "conn_refusal_tests.rs"]
mod refusal_tests;

#[cfg(test)]
#[path = "conn_private_tests.rs"]
mod private_tests;
