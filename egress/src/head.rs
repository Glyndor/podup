//! The head of a request to the proxy: where the client wants to go, and the head that is sent on. The request target is the only source for the destination; the Host header of the client is never read for it.

use std::net::IpAddr;

use crate::rules::{normalise_host, Host};

/// The most bytes a head may take, the blank line included.
pub const MAX_HEAD: usize = 8192;

/// The blank line that ends a head.
const END_OF_HEAD: &[u8] = b"\r\n\r\n";

/// The port an absolute-form request goes to when its target names none.
const DEFAULT_HTTP_PORT: u16 = 80;

/// The scheme an absolute-form target starts with, compared without regard to case.
const HTTP_SCHEME: &str = "http://";

/// Header names that never go to the destination, compared without regard to case.
const DROPPED_HEADERS: [&str; 6] = [
	"host",
	"connection",
	"keep-alive",
	"upgrade",
	"te",
	"trailer",
];

/// What the client asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
	/// A tunnel to a host and port, for a client that asks for `CONNECT`.
	Connect,
	/// A request for a resource on a host, sent in absolute form.
	Http,
}

/// A head that was read whole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
	/// Whether the client asks for a tunnel or for an HTTP request.
	pub kind: Kind,
	/// The destination host, normalised.
	pub host: Host,
	/// The destination port.
	pub port: u16,
	/// How many bytes of the buffer the head took; what follows belongs to the body or the tunnel.
	pub consumed: usize,
	/// The head to send to the destination. Empty for `Kind::Connect`.
	pub upstream: Vec<u8>,
}

/// Why a head is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeadError {
	/// The head is longer than `MAX_HEAD`.
	TooLarge,
	/// The head is not valid HTTP, or it has line ends or bytes that are not allowed.
	Malformed,
	/// The target is `*` or a path, which only a server can answer.
	NotProxy,
	/// The target does not use the `http` scheme.
	Scheme,
	/// The target does not name a usable host, port or authority.
	Target,
}

impl HeadError {
	/// The word a log line carries for this reason.
	pub fn as_str(self) -> &'static str {
		match self {
			HeadError::TooLarge => "too_large",
			HeadError::Malformed => "malformed",
			HeadError::NotProxy => "not_proxy",
			HeadError::Scheme => "scheme",
			HeadError::Target => "target",
		}
	}
}

/// Reads the head at the start of `buf`. `Ok(None)` means the head is not whole yet and more bytes are needed.
pub fn parse(buf: &[u8]) -> Result<Option<Request>, HeadError> {
	let Some(consumed) = head_length(buf) else {
		return if buf.len() >= MAX_HEAD {
			Err(HeadError::TooLarge)
		} else {
			Ok(None)
		};
	};
	let (head, _) = buf.split_at_checked(consumed).ok_or(HeadError::Malformed)?;
	check_line_ends(head)?;

	let mut headers = [httparse::EMPTY_HEADER; 64];
	let mut parsed = httparse::Request::new(&mut headers);
	match parsed.parse(head) {
		Ok(httparse::Status::Complete(end)) if end == head.len() => {}
		_ => return Err(HeadError::Malformed),
	}
	let method = parsed.method.ok_or(HeadError::Malformed)?;
	let target = parsed.path.ok_or(HeadError::Malformed)?;
	let version = match parsed.version {
		Some(0) => "HTTP/1.0",
		Some(1) => "HTTP/1.1",
		_ => return Err(HeadError::Malformed),
	};
	let fields = &*parsed.headers;

	if method == "CONNECT" {
		let (host, port) = split_authority(target, None).ok_or(HeadError::Target)?;
		return Ok(Some(Request {
			kind: Kind::Connect,
			host,
			port,
			consumed,
			upstream: Vec::new(),
		}));
	}

	let (host, port, path) = absolute_target(target)?;
	check_body_length(fields, version == "HTTP/1.0")?;
	let upstream = upstream_head(method, &path, version, &host, port, fields)?;
	Ok(Some(Request {
		kind: Kind::Http,
		host,
		port,
		consumed,
		upstream,
	}))
}

/// The length of the head when the blank line that ends it is present. Only the first `MAX_HEAD` bytes are searched, so a longer buffer is never scanned past the limit.
fn head_length(buf: &[u8]) -> Option<usize> {
	buf.get(..MAX_HEAD)
		.unwrap_or(buf)
		.windows(END_OF_HEAD.len())
		.position(|window| window == END_OF_HEAD)
		.map(|at| at + END_OF_HEAD.len())
}

/// Refuse a request whose body length the destination could read in more than one way. The proxy passes the body on without reading it, so the destination must read its length in one way only: one plain Content-Length, or one chunked Transfer-Encoding on an HTTP/1.1 request, never both. Any other coding or a repeated header is refused too.
fn check_body_length(fields: &[httparse::Header<'_>], http10: bool) -> Result<(), HeadError> {
	let lengths = named_values(fields, "content-length");
	let codings = named_values(fields, "transfer-encoding");
	if lengths.len() > 1 || codings.len() > 1 {
		return Err(HeadError::Malformed);
	}
	match (lengths.first(), codings.first()) {
		(Some(_), Some(_)) => Err(HeadError::Malformed),
		(Some(length), None) => check_length_value(length),
		(None, Some(coding)) => check_coding(coding, http10),
		(None, None) => Ok(()),
	}
}

/// The raw values of every header with this name, compared without regard to case.
fn named_values<'a>(fields: &[httparse::Header<'a>], name: &str) -> Vec<&'a [u8]> {
	fields
		.iter()
		.filter(|field| field.name.eq_ignore_ascii_case(name))
		.map(|field| field.value)
		.collect()
}

/// A Content-Length value is one or more ASCII digits and nothing else, and it must fit in a `u64`.
fn check_length_value(value: &[u8]) -> Result<(), HeadError> {
	let text = std::str::from_utf8(value).map_err(|_| HeadError::Malformed)?;
	let plain = !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
	if plain && text.parse::<u64>().is_ok() {
		Ok(())
	} else {
		Err(HeadError::Malformed)
	}
}

/// A Transfer-Encoding must be exactly `chunked`, without regard to case, and an HTTP/1.0 request has no chunked body.
fn check_coding(value: &[u8], http10: bool) -> Result<(), HeadError> {
	let text = std::str::from_utf8(value).map_err(|_| HeadError::Malformed)?;
	if http10 || !text.eq_ignore_ascii_case("chunked") {
		Err(HeadError::Malformed)
	} else {
		Ok(())
	}
}

/// Refuse a head with a line end that is not CRLF, a NUL byte, or an empty first line.
fn check_line_ends(head: &[u8]) -> Result<(), HeadError> {
	if head.starts_with(b"\r\n") || head.contains(&0) {
		return Err(HeadError::Malformed);
	}
	let mut previous: Option<u8> = None;
	for &byte in head {
		match (previous, byte) {
			(_, b'\n') if previous != Some(b'\r') => return Err(HeadError::Malformed),
			(Some(b'\r'), next) if next != b'\n' => return Err(HeadError::Malformed),
			_ => {}
		}
		previous = Some(byte);
	}
	Ok(())
}

/// Read an absolute-form target into the destination, the port and the path to request.
fn absolute_target(target: &str) -> Result<(Host, u16, String), HeadError> {
	if target == "*" || target.starts_with('/') {
		return Err(HeadError::NotProxy);
	}
	let scheme = target.get(..HTTP_SCHEME.len()).ok_or(HeadError::Scheme)?;
	if !scheme.eq_ignore_ascii_case(HTTP_SCHEME) {
		return Err(HeadError::Scheme);
	}
	if target.contains('#') {
		return Err(HeadError::Target);
	}
	let rest = target.get(HTTP_SCHEME.len()..).ok_or(HeadError::Target)?;
	let authority_end = rest.find(['/', '?']).unwrap_or(rest.len());
	let (authority, tail) = rest
		.split_at_checked(authority_end)
		.ok_or(HeadError::Target)?;
	let (host, port) =
		split_authority(authority, Some(DEFAULT_HTTP_PORT)).ok_or(HeadError::Target)?;
	let path = if tail.is_empty() {
		"/".to_string()
	} else if tail.starts_with('?') {
		format!("/{tail}")
	} else {
		tail.to_string()
	};
	Ok((host, port, path))
}

/// Build the request line, the Host line, the kept headers and `Connection: close` that go to the destination.
fn upstream_head(
	method: &str,
	path: &str,
	version: &str,
	host: &Host,
	port: u16,
	fields: &[httparse::Header<'_>],
) -> Result<Vec<u8>, HeadError> {
	let connection_tokens = connection_tokens(fields)?;
	let mut out: Vec<u8> = Vec::new();
	push_line(
		&mut out,
		&[
			method.as_bytes(),
			b" ",
			path.as_bytes(),
			b" ",
			version.as_bytes(),
		],
	);
	let host_line = host_header(host, port);
	push_line(&mut out, &[b"Host: ", host_line.as_bytes()]);
	for field in fields {
		if is_dropped(field.name, &connection_tokens) {
			continue;
		}
		push_line(&mut out, &[field.name.as_bytes(), b": ", field.value]);
	}
	out.extend_from_slice(b"Connection: close\r\n\r\n");
	Ok(out)
}

/// The Host header value: the name or address, and the port when it is not 80.
fn host_header(host: &Host, port: u16) -> String {
	let name = match host {
		Host::Name(name) => name.clone(),
		Host::Address(IpAddr::V4(v4)) => v4.to_string(),
		Host::Address(IpAddr::V6(v6)) => format!("[{v6}]"),
	};
	if port == DEFAULT_HTTP_PORT {
		name
	} else {
		format!("{name}:{port}")
	}
}

/// The header names listed in the `Connection` headers of the client. A token that names a body length header is refused, because dropping that header would leave the body with no stated length.
fn connection_tokens<'a>(fields: &[httparse::Header<'a>]) -> Result<Vec<&'a str>, HeadError> {
	let mut tokens: Vec<&'a str> = Vec::new();
	for field in fields
		.iter()
		.filter(|field| field.name.eq_ignore_ascii_case("connection"))
	{
		let text = std::str::from_utf8(field.value).map_err(|_| HeadError::Malformed)?;
		tokens.extend(
			text.split(',')
				.map(|token| token.trim_matches(|c| c == ' ' || c == '\t'))
				.filter(|token| !token.is_empty()),
		);
	}
	if tokens.iter().any(|token| names_body_length(token)) {
		return Err(HeadError::Malformed);
	}
	Ok(tokens)
}

/// True when a `Connection` token names a header that states the body length.
fn names_body_length(token: &str) -> bool {
	token.eq_ignore_ascii_case("content-length") || token.eq_ignore_ascii_case("transfer-encoding")
}

/// True when a client header must not reach the destination.
fn is_dropped(name: &str, connection_tokens: &[&str]) -> bool {
	DROPPED_HEADERS
		.iter()
		.any(|dropped| name.eq_ignore_ascii_case(dropped))
		|| name
			.get(..6)
			.is_some_and(|prefix| prefix.eq_ignore_ascii_case("proxy-"))
		|| connection_tokens
			.iter()
			.any(|token| token.eq_ignore_ascii_case(name))
}

/// Append each part, then CRLF.
fn push_line(out: &mut Vec<u8>, parts: &[&[u8]]) {
	for part in parts {
		out.extend_from_slice(part);
	}
	out.extend_from_slice(b"\r\n");
}

/// Split an authority into a normalised host and a port. A bracketed IPv6 address and a name are both allowed; a port missing from the text takes `default_port`, and when there is none the authority is refused.
fn split_authority(authority: &str, default_port: Option<u16>) -> Option<(Host, u16)> {
	if authority.is_empty() || authority.contains('@') || authority.contains(' ') {
		return None;
	}
	let (host_text, port_text) = if authority.starts_with('[') {
		let close = authority.find(']')?;
		let (host, after) = authority.split_at_checked(close + 1)?;
		if after.is_empty() {
			(host, None)
		} else {
			(host, Some(after.strip_prefix(':')?))
		}
	} else {
		match authority.split_once(':') {
			None => (authority, None),
			Some((host, port)) if !port.contains(':') => (host, Some(port)),
			Some(_) => return None,
		}
	};
	let port = match port_text {
		None => default_port?,
		Some(text) => parse_port(text)?,
	};
	let host = normalise_host(host_text).ok()?;
	Some((host, port))
}

/// Read a port: one to five ASCII digits, from 1 to 65535.
fn parse_port(text: &str) -> Option<u16> {
	if text.is_empty() || text.len() > 5 || !text.bytes().all(|b| b.is_ascii_digit()) {
		return None;
	}
	text.parse::<u16>().ok().filter(|port| *port != 0)
}

#[cfg(test)]
#[path = "head_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "head_edge_tests.rs"]
mod edge_tests;

#[cfg(test)]
#[path = "head_frame_tests.rs"]
mod frame_tests;
