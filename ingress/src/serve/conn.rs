//! One connection, from its first byte to its last.

use std::net::IpAddr;
use std::sync::Arc;

use podup_wire::sink::now_secs;
use tokio::io::AsyncReadExt;
use tokio::net::TcpStream;
use tokio::time::Instant;

use super::answer::{before, linger, refuse, within};
use super::forward::{self, Failed};
use super::Shared;
use crate::flow::event::{self, Seen};
use crate::policy::Limits;
use crate::request::client::identify;
use crate::request::head::{self, Raw};
use crate::request::judge::judge;
use crate::request::upstream;
use crate::Refusal;
use crate::HEAD_CAP;

/// Logs a refusal and answers it.
async fn deny(shared: &Shared, client: &mut TcpStream, seen: &Seen, refusal: Refusal) {
	let Refusal { rule, status } = refusal;
	shared.log(event::refused(
		now_secs(),
		&rule,
		status,
		&shared.policy,
		seen,
	));
	refuse(client, status).await;
}

/// Adds the bytes of one read to the head being read. `scanned` is how much of the buffer the search for the end of the
/// head has already passed, and the search resumes there, so each byte of the head is searched once. Gives the head when
/// it is whole, and the offset this search started at (the work of the search is the buffer's length minus that offset).
fn feed(
	buffer: &mut Vec<u8>,
	scanned: &mut usize,
	piece: &[u8],
	limits: &Limits,
) -> Result<(Option<Raw>, usize), Failed> {
	buffer.extend_from_slice(piece);
	if buffer.len() > HEAD_CAP {
		return Err(Failed::Refused(Refusal::new("limit.head", 431)));
	}
	let from = *scanned;
	let raw = head::read_from(buffer, from, limits.head_bytes, limits.headers)
		.map_err(Failed::Refused)?;
	*scanned = buffer.len().saturating_sub(head::RESUME_BACK);
	Ok((raw, from))
}

/// Reads the head, and gives back the bytes that came after it.
async fn read_head(client: &mut TcpStream, limits: &Limits) -> Result<(Raw, Vec<u8>), Failed> {
	let mut buffer = Vec::new();
	let mut chunk = vec![0u8; 8192];
	let mut scanned = 0usize;
	loop {
		let read = client.read(&mut chunk).await.map_err(|_| Failed::Gone)?;
		if read == 0 {
			return Err(Failed::Gone);
		}
		let piece = chunk.get(..read).unwrap_or_default();
		let (found, _) = feed(&mut buffer, &mut scanned, piece, limits)?;
		if let Some(raw) = found {
			let rest = buffer.split_off(raw.bytes.len());
			return Ok((raw, rest));
		}
	}
}

/// What the log may say about a head.
fn note(seen: &mut Seen, raw: &Raw) {
	seen.method = raw.method.clone();
	seen.host = raw
		.fields
		.iter()
		.find(|(name, _)| name.eq_ignore_ascii_case("host"))
		.map(|(_, value)| String::from_utf8_lossy(value).into_owned())
		.unwrap_or_default();
	seen.path = raw.target.split('?').next().unwrap_or_default().to_string();
}

/// Serves one connection that passed the limits applied at the door.
pub(crate) async fn serve(shared: &Arc<Shared>, client: &mut TcpStream, peer: IpAddr) {
	let policy = &shared.policy;
	let limits = &policy.limits;
	let deadline = limits.request.map(|limit| Instant::now() + limit);
	let mut seen = Seen {
		client: peer.to_canonical().to_string(),
		..Seen::default()
	};
	let reading = before(deadline, read_head(client, limits));
	let (raw, rest) = match within(limits.head, reading).await {
		Some(Ok(Ok(read))) => read,
		// Reading a head never starts a response, so `Truncated` cannot come from it.
		Some(Ok(Err(Failed::Gone | Failed::Truncated(_)))) => return,
		Some(Ok(Err(Failed::Refused(refusal)))) | Some(Err(refusal)) => {
			return deny(shared, client, &seen, refusal).await
		}
		None => {
			let late = Refusal::new("limit.head-time", 408);
			return deny(shared, client, &seen, late).await;
		}
	};
	note(&mut seen, &raw);
	// The order of the checks: the head is read within its time and size limits first, so a connection that never
	// sends one spends no rate and only holds its seat until the head timeout. Then the client named by the head
	// (behind a declared proxy) takes its seat, so a request that gets no seat spends no rate at all. Then the client's
	// rate, and only then the global rate, so a request that its own client refuses never spends the rate shared by
	// everybody. Then the head is checked and judged. Each request is charged once, so a refusal is charged to the
	// request that caused it and is logged with its method, host and path.
	let now = Instant::now();
	let (address, trusted) = identify(&policy.trusted, peer, &raw.fields);
	let _seat = if trusted {
		seen.client = address.to_string();
		match shared.clients.take_seat(address, now) {
			Ok(seat) => Some(seat),
			Err(refusal) => return deny(shared, client, &seen, refusal).await,
		}
	} else {
		None
	};
	if let Err(refusal) = shared.clients.charge_rate(address, now) {
		return deny(shared, client, &seen, refusal).await;
	}
	if let Err(refusal) = shared.gate.charge_rate(now) {
		return deny(shared, client, &seen, refusal).await;
	}
	let request = match head::check(raw) {
		Ok(request) => request,
		Err(refusal) => return deny(shared, client, &seen, refusal).await,
	};
	let verdict = match judge(policy, &request) {
		Ok(verdict) => verdict,
		Err(refusal) => return deny(shared, client, &seen, refusal).await,
	};
	let out = match upstream::head(policy, &verdict, &request, peer) {
		Ok(out) => out,
		Err(refusal) => return deny(shared, client, &seen, refusal).await,
	};
	let opened = before(deadline, forward::connect(policy, &shared.resolver, &out))
		.await
		.unwrap_or_else(|late| Err(Failed::Refused(late)));
	let done = match opened {
		Err(failed) => Err(failed),
		Ok(mut server) if verdict.upgrade.is_empty() => {
			forward::exchange(client, &mut server, &request, &rest, limits, deadline).await
		}
		Ok(mut server) => {
			let asked = &verdict.upgrade;
			forward::switch(
				client,
				&mut server,
				&request,
				&rest,
				asked,
				limits,
				deadline,
			)
			.await
		}
	};
	// The upstream is closed by now, so a refused body is never completed.
	match done {
		Ok(status) => {
			shared.log(event::request(now_secs(), status, policy, &seen));
			linger(client).await;
		}
		Err(Failed::Refused(refusal)) => deny(shared, client, &seen, refusal).await,
		// The response had started: no second answer can be sent, so the cut is only logged.
		Err(Failed::Truncated(refusal)) => {
			let Refusal { rule, status } = refusal;
			shared.log(event::refused(now_secs(), &rule, status, policy, &seen));
		}
		Err(Failed::Gone) => {}
	}
}

#[cfg(test)]
#[path = "conn_tests.rs"]
mod tests;
