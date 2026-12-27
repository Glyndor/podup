//! The upstream side of one request: connect, send the head and the body, and bring the answer back.

use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use podup_wire::host::Host;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::{timeout_at, Instant};

use super::answer::{before, within};
use super::resolve::Resolver;
use super::upgrade;
use crate::flow::body::{copy_chunked, copy_length, copy_rest, send, BodyError};
use crate::flow::response::{self, ResponseHead};
use crate::policy::{Limits, Policy};
use crate::request::head::{same_method, Body, Head};
use crate::Refusal;
use crate::HEAD_CAP;

/// Why a request got no answer from the upstream.
#[derive(Debug)]
pub(crate) enum Failed {
	/// The client is to be told.
	Refused(Refusal),
	/// The client went away.
	Gone,
	/// The response had started and was cut: the client is closed without a second answer, and the cut is logged.
	Truncated(Refusal),
}

fn refused(rule: &str, status: u16) -> Failed {
	Failed::Refused(Refusal::new(rule, status))
}

fn invalid() -> Failed {
	refused("upstream.invalid", 502)
}

fn late() -> Failed {
	refused("upstream.timeout", 504)
}

/// The most time one address of a name may take to answer before the next one is tried: a share of `connect-secs`, and
/// never more than this.
const ADDRESS_SHARE_MAX: Duration = Duration::from_secs(5);

/// The time each address but the last of a name gets to accept a connection: `connect-secs` split evenly between the
/// addresses, at most `ADDRESS_SHARE_MAX`. The last address has no share of its own and uses what is left of the whole
/// limit. With `connect-secs` off there is no whole limit, so every address but the last still gets `ADDRESS_SHARE_MAX`.
fn address_share(connect: Option<Duration>, addresses: usize) -> Option<Duration> {
	let count = u32::try_from(addresses.max(1)).unwrap_or(u32::MAX);
	match connect {
		Some(total) => Some((total / count).min(ADDRESS_SHARE_MAX)),
		None => Some(ADDRESS_SHARE_MAX),
	}
}

/// Opens the connection to the upstream and sends the head. The name lookup, the connect and the head write share one
/// deadline, the `connect-secs` limit; the lookup itself keeps running in the resolver when the deadline passes. The
/// addresses of a name are tried in the order the resolver gave them, and the first one that accepts is used. Every
/// address but the last gets only its share of the limit, so one that never answers does not use up the others' time.
/// With `connect-secs` off the whole limit has no deadline, and the last address has no deadline of its own either;
/// every address but the last still gets `ADDRESS_SHARE_MAX`.
/// A refused connection and a late one are different outcomes with different rule ids. When no address accepts, the
/// answer those addresses came from is dropped, so the next request resolves the name again.
pub(crate) async fn connect(
	policy: &Policy,
	resolver: &Resolver,
	head: &[u8],
) -> Result<TcpStream, Failed> {
	let (host, port) = &policy.upstream;
	let mut resolved: Vec<IpAddr> = Vec::new();
	let mut connected = false;
	let opening = async {
		let addresses = match host {
			Host::Address(address) => vec![*address],
			Host::Name(name) => {
				resolved = resolver
					.resolve(name, *port)
					.await
					.map_err(|_| refused("upstream.unreachable", 503))?;
				resolved.clone()
			}
		};
		let count = addresses.len();
		let share = address_share(policy.limits.connect, count);
		let mut accepted = None;
		for (index, address) in addresses.into_iter().enumerate() {
			let attempt = TcpStream::connect(SocketAddr::new(address, *port));
			let attempt = if index + 1 < count {
				within(share, attempt).await
			} else {
				Some(attempt.await)
			};
			if let Some(Ok(stream)) = attempt {
				accepted = Some(stream);
				break;
			}
		}
		let mut upstream = accepted.ok_or_else(|| refused("upstream.unreachable", 503))?;
		connected = true;
		upstream.write_all(head).await.map_err(|_| invalid())?;
		Ok(upstream)
	};
	let outcome = within(policy.limits.connect, opening).await;
	if !connected {
		for address in resolved {
			resolver.forget(address);
		}
	}
	match outcome {
		Some(opened) => opened,
		None => Err(late()),
	}
}

/// Reads the response head, and gives back the bytes that came after it and the deadline of the response: `response`
/// from its first byte. A head over `HEAD_CAP` is refused whatever `max` says.
async fn read_response<R: AsyncRead + Unpin>(
	from: &mut R,
	max: Option<usize>,
	upgrading: &[String],
	response: Option<Duration>,
) -> Result<(ResponseHead, Vec<u8>, Option<Instant>), Failed> {
	let mut buffer = Vec::new();
	let mut chunk = vec![0u8; 8192];
	let mut until = None;
	loop {
		let read = from.read(&mut chunk).await.map_err(|_| invalid())?;
		if read == 0 {
			return Err(invalid());
		}
		until = until.or_else(|| response.map(|limit| Instant::now() + limit));
		buffer.extend_from_slice(chunk.get(..read).unwrap_or_default());
		if buffer.len() > HEAD_CAP {
			return Err(invalid());
		}
		if let Some(head) = response::parse(&buffer, max, upgrading).map_err(|_| invalid())? {
			let rest = buffer.split_off(head.consumed);
			return Ok((head, rest, until));
		}
	}
}

/// Writes the response to the client. A response that stops short is left short; one that is still going at `until`
/// is cut, and that is the only way it ends with a failure.
async fn relay_response<R, W>(
	from: &mut R,
	to: &mut W,
	answer: &ResponseHead,
	rest: &[u8],
	method: &str,
	limits: &Limits,
	until: Option<Instant>,
) -> Result<(), Failed>
where
	R: AsyncRead + Unpin,
	W: tokio::io::AsyncWrite + Unpin,
{
	let idle = limits.response_idle;
	let copying = async {
		if send(to, &answer.bytes, idle).await.is_err()
			|| answer.no_body
			|| same_method(method, "HEAD")
		{
			return;
		}
		let _ = match answer.length {
			Some(length) => copy_length(from, to, rest, length, idle).await,
			None => copy_rest(from, to, rest, idle).await,
		};
	};
	match until {
		Some(at) => timeout_at(at, copying)
			.await
			.map_err(|_| Failed::Truncated(Refusal::new("limit.response-secs", answer.status))),
		None => {
			copying.await;
			Ok(())
		}
	}
}

/// What a body that did not get through means for the client.
fn body_failed(error: BodyError) -> Option<Failed> {
	match error {
		BodyError::TooLarge => Some(refused("limit.body", 413)),
		BodyError::Malformed | BodyError::LineTooLong => Some(refused("core.malformed", 400)),
		// The same rule id and status as a head over its limit.
		BodyError::SectionTooLarge => Some(refused("limit.head", 431)),
		BodyError::Stalled => Some(refused("limit.body-time", 408)),
		BodyError::Source => Some(Failed::Gone),
		// The upstream stopped reading; it may have answered already.
		BodyError::Sink => None,
	}
}

/// An ordinary request: the body goes up while the answer is awaited. Gives the status.
pub(crate) async fn exchange(
	client: &mut TcpStream,
	upstream: &mut TcpStream,
	request: &Head,
	held: &[u8],
	limits: &Limits,
	deadline: Option<Instant>,
) -> Result<u16, Failed> {
	if request.expect_continue && request.body != Body::None {
		let telling = client.write_all(b"HTTP/1.1 100 Continue\r\n\r\n");
		before(deadline, telling)
			.await
			.map_err(Failed::Refused)?
			.map_err(|_| Failed::Gone)?;
	}
	let (mut from_client, mut to_client) = client.split();
	let (mut from_upstream, mut to_upstream) = upstream.split();
	let answered;
	{
		let pump = async {
			let copying = async {
				match request.body {
					Body::None => Ok(()),
					Body::Length(length) => {
						let idle = limits.body_idle;
						copy_length(&mut from_client, &mut to_upstream, held, length, idle).await
					}
					Body::Chunked => {
						copy_chunked(
							&mut from_client,
							&mut to_upstream,
							held,
							limits.body_bytes,
							limits.head_bytes,
							limits.headers,
							limits.body_idle,
						)
						.await
					}
				}
			};
			match deadline {
				Some(at) => timeout_at(at, copying)
					.await
					.unwrap_or(Err(BodyError::Stalled)),
				None => copying.await,
			}
		};
		let answering = read_response(
			&mut from_upstream,
			limits.response_head_bytes,
			&[],
			limits.response,
		);
		tokio::pin!(pump, answering);
		let early = tokio::select! {
			biased;
			sent = &mut pump => {
				if let Some(failed) = sent.err().and_then(body_failed) {
					return Err(failed);
				}
				None
			}
			got = &mut answering => Some(got),
		};
		answered = match early {
			Some(got) => got?,
			None => within(limits.upstream, &mut answering)
				.await
				.ok_or_else(late)??,
		};
	}
	let (answer, rest, until) = answered;
	relay_response(
		&mut from_upstream,
		&mut to_client,
		&answer,
		&rest,
		&request.method,
		limits,
		until,
	)
	.await?;
	Ok(answer.status)
}

/// A request to switch protocols: what the client sends ahead is held until the upstream answers.
pub(crate) async fn switch(
	client: &mut TcpStream,
	upstream: &mut TcpStream,
	request: &Head,
	held: &[u8],
	upgrading: &[String],
	limits: &Limits,
	deadline: Option<Instant>,
) -> Result<u16, Failed> {
	let too_much = || refused("core.malformed", 400);
	let mut held = held.to_vec();
	if held.len() > limits.upgrade_hold_bytes {
		return Err(too_much());
	}
	let (answer, rest, until) = {
		let (mut from_client, _) = client.split();
		let (mut from_upstream, _) = upstream.split();
		// The whole wait for the 101 is inside the request deadline, like the head, the body and the connect.
		let answering = before(
			deadline,
			within(
				limits.upstream,
				read_response(
					&mut from_upstream,
					limits.response_head_bytes,
					upgrading,
					limits.response,
				),
			),
		);
		tokio::pin!(answering);
		let mut chunk = vec![0u8; 4096];
		loop {
			tokio::select! {
				biased;
				read = before(deadline, from_client.read(&mut chunk)) => {
					let read = match read {
						Ok(Ok(read)) => read,
						Ok(Err(_)) => return Err(Failed::Gone),
						Err(refusal) => return Err(Failed::Refused(refusal)),
					};
					if read == 0 {
						return Err(Failed::Gone);
					}
					held.extend_from_slice(chunk.get(..read).unwrap_or_default());
					if held.len() > limits.upgrade_hold_bytes {
						return Err(too_much());
					}
				}
				got = &mut answering => break got.map_err(Failed::Refused)?.ok_or_else(late)??,
			}
		}
	};
	if !answer.switching {
		let (mut from_upstream, _) = upstream.split();
		let method = &request.method;
		relay_response(
			&mut from_upstream,
			client,
			&answer,
			&rest,
			method,
			limits,
			until,
		)
		.await?;
		return Ok(answer.status);
	}
	let mut first = answer.bytes.clone();
	first.extend_from_slice(&rest);
	// Whether the 101 reached the client is not told apart here: the request was sent on and answered 101, so it is
	// logged once, like every request. The lifetime of the relay is `upgrade-max-secs`, not `response-secs`.
	let _ = upgrade::run(client, upstream, &first, &held, limits).await;
	Ok(answer.status)
}

#[cfg(test)]
#[path = "forward_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "forward_relay_tests.rs"]
mod relay_tests;

#[cfg(test)]
#[path = "forward_share_tests.rs"]
mod share_tests;
