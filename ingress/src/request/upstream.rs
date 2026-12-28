//! The head that goes to the upstream: the client's, minus what belongs to this hop, plus who the client is.
//!
//! # Which headers the upstream reads
//!
//! In `forwarded rewrite` mode (the default) the filter writes `X-Forwarded-For`, `X-Real-IP`, `X-Forwarded-Host` and
//! `X-Forwarded-Proto` itself. A client's `Forwarded` and `X-Real-IP` are always dropped, and its `X-Forwarded-For`,
//! `X-Forwarded-Host` and `X-Forwarded-Proto` are dropped too unless the peer is a declared proxy, whose
//! `X-Forwarded-For` extends the chain and whose scheme is the one `X-Forwarded-Proto` names. Every other header a client
//! sends is relayed unchanged unless a `strip` rule removes it. So a vendor header that carries a client address, such as
//! `Client-IP`, `True-Client-IP`, `CF-Connecting-IP`, `X-Client-IP`, `X-Cluster-Client-IP`, `Fly-Client-IP`,
//! `Fastly-Client-IP`, `X-Originating-IP`, `X-Real-Client-IP`, `X-Forwarded-Client-IP`, `X-Original-Forwarded-For`,
//! `X-Envoy-External-Address`, `X-Appengine-User-IP`, `CloudFront-Viewer-Address` or `CloudFront-Forwarded-For`,
//! reaches the upstream as the client sent it, except `X-Forwarded-Client-IP`, which the rewrite drops from a peer that
//! is not a declared proxy. The baseline pack strips this list with the rule `base.client-identity`, which an operator
//! can exempt by its id; an operator whose upstream reads another such header adds a `strip` rule for it.
//! The baseline pack also refuses a request that carries `Remote-User`, or one of the names an authenticating proxy writes
//! for the user, with `base.identity`, since no client sends them.

use std::collections::HashSet;
use std::net::IpAddr;

use podup_wire::framing::connection_tokens;

use super::client::identify;
use super::head::{port_of, Head};
use super::judge::Verdict;
use crate::header::header_key;
use crate::policy::{Forwarded, Policy, Proto};
use crate::Refusal;

/// Headers that belong to one hop and never go on.
const HOP: [&str; 7] = [
	"host",
	"connection",
	"keep-alive",
	"upgrade",
	"te",
	"trailer",
	"expect",
];

/// The parts of one `X-Forwarded-For` value: split on commas, trimmed, without the empty ones.
fn parts(value: &[u8]) -> Vec<&[u8]> {
	value
		.split(|b| *b == b',')
		.map(|part| part.trim_ascii())
		.filter(|part| !part.is_empty())
		.collect()
}

/// Whether the canonical `name` (see `header_key`) is one of the forwarded headers.
fn forwarded_header(name: &str) -> bool {
	name == "forwarded" || name == "x-real-ip" || name.starts_with("x-forwarded-")
}

fn line(out: &mut Vec<u8>, name: &str, value: &[u8]) {
	out.extend_from_slice(name.as_bytes());
	out.extend_from_slice(b": ");
	out.extend_from_slice(value);
	out.extend_from_slice(b"\r\n");
}

/// The `Host` value the upstream reads: the judged name, with the request's port after it when the policy declares that
/// port and it is not the default of the announced `scheme`. The name is judged by the policy; the port never refuses.
/// When the scheme is not `known`, no port is its default, so a declared port stays.
fn host_value(
	policy: &Policy,
	verdict: &Verdict,
	request: &Head,
	scheme: &[u8],
	known: bool,
) -> Option<String> {
	let name = verdict.host.as_ref()?;
	let default: u16 = if scheme == b"https" { 443 } else { 80 };
	match request.host.as_deref().and_then(port_of) {
		Some(port) if policy.public_ports.contains(&port) && (!known || port != default) => {
			Some(format!("{name}:{port}"))
		}
		_ => Some(name.clone()),
	}
}

/// Writes the head for the upstream.
///
/// # Errors
///
/// `core.malformed` (400) when a trusted peer sent more than one `X-Forwarded-Proto`, or a scheme that is neither `http`
/// nor `https`: the upstream would be told two schemes, and the filter does not pick one.
pub fn head(
	policy: &Policy,
	verdict: &Verdict,
	request: &Head,
	peer: IpAddr,
) -> Result<Vec<u8>, Refusal> {
	let peer = peer.to_canonical();
	let (client, trusted) = identify(&policy.trusted, peer, &request.fields);
	let rewrite = policy.forwarded == Forwarded::Rewrite;
	let lines: Vec<httparse::Header<'_>> = request
		.fields
		.iter()
		.map(|(name, value)| httparse::Header { name, value })
		.collect();
	// The keys are computed once: the loop below checks every field against them, and a field costs one lookup.
	let listed: HashSet<String> = connection_tokens(&lines)
		.unwrap_or_default()
		.into_iter()
		.map(header_key)
		.collect();
	let strip_names: HashSet<String> = policy
		.strips
		.iter()
		.flat_map(|rule| rule.headers.iter())
		.map(|name| header_key(name))
		.collect();

	let mut out = Vec::new();
	let query = request
		.target
		.query
		.as_ref()
		.map_or_else(String::new, |q| format!("?{q}"));
	let version = if request.http10 { "1.0" } else { "1.1" };
	let first = format!(
		"{} {}{query} HTTP/{version}\r\n",
		request.method, request.target.raw_path
	);
	out.extend_from_slice(first.as_bytes());
	// The `Host` line goes here once the announced scheme is known, below the scheme's default port check.
	let host_at = out.len();
	let mut chain: Vec<&[u8]> = Vec::new();
	let mut peer_protos = 0usize;
	let mut peer_scheme: Option<Vec<u8>> = None;
	let mut kept_protos = 0usize;
	let mut kept_scheme: Option<Vec<u8>> = None;
	for (name, value) in &request.fields {
		let low = header_key(name);
		if HOP.contains(&low.as_str())
			|| low.starts_with("proxy-")
			|| listed.contains(&low)
			|| strip_names.contains(&low)
		{
			continue;
		}
		if rewrite && forwarded_header(&low) {
			// Only the hyphen spelling is believed; an underscore twin is dropped like an untrusted one.
			let hyphen = !name.contains('_');
			// `Forwarded` is the other spelling of the client's identity, and the filter writes none of its own: a peer's
			// is dropped, so the upstream reads only the identity computed here.
			if !trusted || low == "x-real-ip" || low == "forwarded" || !hyphen {
				continue;
			}
			if low == "x-forwarded-for" {
				chain.extend(parts(value));
				continue;
			}
			// The scheme is one value, written once below: the first element of the one line the peer sent.
			if low == "x-forwarded-proto" {
				peer_protos += 1;
				peer_scheme = parts(value)
					.first()
					.map(|scheme| scheme.to_ascii_lowercase());
				continue;
			}
			// The host the policy allows is the filter's own: a peer's `X-Forwarded-Host` is never relayed.
			if low == "x-forwarded-host" {
				continue;
			}
		}
		// In `keep` the client's `X-Forwarded-Proto` is passed on as sent, so the service reads it: it is counted here. Only
		// the hyphen spelling is believed, as in `rewrite`: a service that ignores `_` in a header name would not read the
		// twin, so the twin is passed on and decides nothing.
		if !rewrite && low == "x-forwarded-proto" && !name.contains('_') {
			let values = parts(value);
			kept_protos += 1;
			kept_scheme = match values.as_slice() {
				[only] => Some(only.to_ascii_lowercase()),
				_ => None,
			};
		}
		line(&mut out, name, value);
	}
	// The scheme the service reads, and whether it is certain. In `rewrite` the filter writes the scheme itself: the peer's
	// when it sent exactly one, else the policy's; an ambiguous or unknown scheme from a trusted peer is refused, the way an
	// ambiguous forwarded header is. In `keep` the filter writes none, and the service reads the client's `X-Forwarded-Proto`
	// as it is passed on: its one valid value, else the policy's when no line was sent. When lines were sent and none of
	// them is one valid value, the scheme is unknown, and no port is then the default of it, so a declared port stays.
	let policy_scheme: Vec<u8> = match policy.proto {
		Proto::Http => b"http".to_vec(),
		Proto::Https => b"https".to_vec(),
	};
	let ambiguous = || Refusal::new("core.malformed", 400);
	let (scheme, known): (Vec<u8>, bool) = if rewrite {
		match (peer_protos, peer_scheme) {
			(0, _) => (policy_scheme, true),
			(1, Some(scheme)) if scheme == b"http" || scheme == b"https" => (scheme, true),
			_ => return Err(ambiguous()),
		}
	} else {
		match (kept_protos, kept_scheme) {
			(0, _) => (policy_scheme, true),
			(1, Some(scheme)) if scheme == b"http" || scheme == b"https" => (scheme, true),
			_ => (policy_scheme, false),
		}
	};
	let host = host_value(policy, verdict, request, &scheme, known);
	if let Some(host) = &host {
		let rest = out.split_off(host_at);
		line(&mut out, "Host", host.as_bytes());
		out.extend_from_slice(&rest);
	}
	if rewrite {
		let last = peer.to_string();
		chain.push(last.as_bytes());
		line(&mut out, "X-Forwarded-For", &chain.join(&b", "[..]));
		line(&mut out, "X-Real-IP", client.to_string().as_bytes());
		if let Some(host) = &host {
			line(&mut out, "X-Forwarded-Host", host.as_bytes());
		}
		line(&mut out, "X-Forwarded-Proto", &scheme);
	}
	if verdict.upgrade.is_empty() {
		line(&mut out, "Connection", b"close");
	} else {
		line(&mut out, "Connection", b"upgrade");
		line(&mut out, "Upgrade", verdict.upgrade.join(", ").as_bytes());
	}
	out.extend_from_slice(b"\r\n");
	Ok(out)
}

#[cfg(test)]
#[path = "upstream_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "upstream_port_tests.rs"]
mod port_tests;
