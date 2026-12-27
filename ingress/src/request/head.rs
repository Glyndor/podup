//! Reading a request head in two steps. `read` applies the size limits and splits the head into its parts;
//! `check` refuses what two programs could read differently. The split lets the client be named, and charged,
//! before the checks. A head that arrives in pieces is searched for its end once: `read_from` resumes the search where
//! the last read left it, so the work does not grow with the square of the number of reads.

use httparse::Status;
use podup_wire::framing::{check_body_length, check_line_ends, connection_tokens};
use podup_wire::host::{normalise_host, parse_port, Host};

use super::path::{self, Target};
use crate::header::{header_key, underscored_framing};
use crate::policy::is_token;
use crate::Refusal;

/// Whether the method the client sent is `name`. The filter reads a method the way an upstream may: a method name is
/// compared ASCII case-insensitively wherever the filter asks what the request is. An allow-list does not use it: it
/// lets through exactly the spelling it lists.
pub(crate) fn same_method(sent: &str, name: &str) -> bool {
	sent.eq_ignore_ascii_case(name)
}

/// The headers the filter depends on or writes: a `Connection` token that names one of them is refused.
const FILTER_HEADERS: [&str; 8] = [
	"host",
	"content-length",
	"transfer-encoding",
	"x-forwarded-for",
	"x-forwarded-proto",
	"x-forwarded-host",
	"x-real-ip",
	"forwarded",
];

/// How many header lines the first parse makes room for.
const ROOM: usize = 64;

/// A head split into its parts, not yet checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Raw {
	/// The method as sent.
	pub method: String,
	/// The request target as sent.
	pub target: String,
	/// Whether the version is HTTP/1.0.
	pub http10: bool,
	/// The header lines in order: name as sent, value bytes.
	pub fields: Vec<(String, Vec<u8>)>,
	/// The bytes of the head, its blank line included.
	pub bytes: Vec<u8>,
}

/// How the body of a request is framed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Body {
	/// There is none.
	None,
	/// This many bytes.
	Length(u64),
	/// Chunks.
	Chunked,
}

/// A head that passed the checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Head {
	/// The method.
	pub method: String,
	/// The target.
	pub target: Target,
	/// Whether the version is HTTP/1.0.
	pub http10: bool,
	/// The value of the `Host` header.
	pub host: Option<Vec<u8>>,
	/// The header lines.
	pub fields: Vec<(String, Vec<u8>)>,
	/// The body framing.
	pub body: Body,
	/// Whether the client waits for `100 Continue`.
	pub expect_continue: bool,
	/// The protocols the client asks to upgrade to, lowercased.
	pub upgrade: Vec<String>,
	/// How many bytes of the buffer the head took.
	pub consumed: usize,
}

fn malformed() -> Refusal {
	Refusal::new("core.malformed", 400)
}

/// The protocols a request asks to switch to, lowercased. Each member is a token, or a token, one `/` and a token; only
/// space and tab around a member are trimmed. A value that is not UTF-8, or a member outside that grammar, is malformed
/// whatever the policy allows.
fn upgrade_names<'a>(values: impl Iterator<Item = &'a [u8]>) -> Result<Vec<String>, Refusal> {
	let mut names = Vec::new();
	for value in values {
		let text = std::str::from_utf8(value).map_err(|_| malformed())?;
		for member in text
			.split(',')
			.map(|m| m.trim_matches(|c| c == ' ' || c == '\t'))
			.filter(|m| !m.is_empty())
		{
			let mut parts = member.split('/');
			let name = parts.next().unwrap_or_default();
			let version = parts.next();
			let valid = is_token(name) && version.is_none_or(is_token) && parts.next().is_none();
			if !valid {
				return Err(malformed());
			}
			names.push(member.to_ascii_lowercase());
		}
	}
	Ok(names)
}

fn too_large() -> Refusal {
	Refusal::new("limit.head", 431)
}

/// How far back, from the end of the bytes already searched, a resumed search starts. The empty line is decided at its
/// first `\n`, and the byte after it may not have come yet, so the earliest undecided `\n` is two bytes from the end of
/// what was searched (`\n` at `L - 2`, `\r\n` still unread). Three is one byte more: the search never starts past an
/// undecided byte, and the one re-searched byte was decided already, so it finds nothing new.
pub(crate) const RESUME_BACK: usize = 3;

/// Where the head ends: past the first empty line, whichever line ends it has. The search starts at `from`, so a head
/// that arrives in pieces is searched once, not once per piece; `from` is the caller's to keep (see `read_from`).
fn end_of(buf: &[u8], from: usize) -> Option<usize> {
	let from = from.min(buf.len());
	buf.get(from..)?
		.iter()
		.enumerate()
		.find_map(|(offset, byte)| {
			let at = from + offset;
			let rest = buf.get(at + 1..)?;
			if *byte != b'\n' {
				None
			} else if rest.starts_with(b"\n") {
				Some(at + 2)
			} else if rest.starts_with(b"\r\n") {
				Some(at + 3)
			} else {
				None
			}
		})
}

/// The refusal for a head the parser does not take: a wrong version has its own status.
fn unreadable(head: &[u8]) -> Refusal {
	let line = head
		.split(|b| *b == b'\r' || *b == b'\n')
		.next()
		.unwrap_or(head);
	let words: Vec<&[u8]> = line.split(|b| *b == b' ').collect();
	match words.as_slice() {
		[_, _, version]
			if version.starts_with(b"HTTP/")
				&& *version != b"HTTP/1.0"
				&& *version != b"HTTP/1.1" =>
		{
			Refusal::new("core.version", 505)
		}
		_ => malformed(),
	}
}

/// Splits the head at the start of `buf`. `Ok(None)` means more bytes are needed.
///
/// # Errors
///
/// A head over `max_head` bytes or `max_headers` lines, or one that cannot be split.
pub fn read(
	buf: &[u8],
	max_head: Option<usize>,
	max_headers: Option<usize>,
) -> Result<Option<Raw>, Refusal> {
	read_from(buf, 0, max_head, max_headers)
}

/// `read`, for a head that arrives in pieces: the search for its end starts at `from`, which the caller keeps at
/// `RESUME_BACK` bytes before the end of what it has already searched. Searching from 0 always gives the same answer,
/// only at a cost that grows with the square of the pieces.
///
/// # Errors
///
/// As `read`.
pub(crate) fn read_from(
	buf: &[u8],
	from: usize,
	max_head: Option<usize>,
	max_headers: Option<usize>,
) -> Result<Option<Raw>, Refusal> {
	let Some(end) = end_of(buf, from) else {
		return if max_head.is_some_and(|max| buf.len() >= max) {
			Err(too_large())
		} else {
			Ok(None)
		};
	};
	if max_head.is_some_and(|max| end > max) {
		return Err(too_large());
	}
	let head = buf.get(..end).ok_or_else(malformed)?;
	let mut room = ROOM;
	loop {
		let mut space = vec![httparse::EMPTY_HEADER; room];
		let mut request = httparse::Request::new(&mut space);
		match request.parse(head) {
			Ok(Status::Complete(taken)) if taken == head.len() => {}
			Err(httparse::Error::TooManyHeaders) => {
				if max_headers.is_some_and(|max| room >= max) || room > head.len() {
					return Err(too_large());
				}
				let most = max_headers.unwrap_or(usize::MAX).max(ROOM + 1);
				room = room.saturating_mul(2).min(most);
				continue;
			}
			_ => return Err(unreadable(head)),
		}
		if max_headers.is_some_and(|max| request.headers.len() > max) {
			return Err(too_large());
		}
		let (Some(method), Some(target), Some(version)) =
			(request.method, request.path, request.version)
		else {
			return Err(malformed());
		};
		return Ok(Some(Raw {
			method: method.to_string(),
			target: target.to_string(),
			http10: version == 0,
			fields: request
				.headers
				.iter()
				.map(|h| (h.name.to_string(), h.value.to_vec()))
				.collect(),
			bytes: head.to_vec(),
		}));
	}
}

/// The values of every header called `name`.
fn values<'a>(fields: &'a [(String, Vec<u8>)], name: &'a str) -> impl Iterator<Item = &'a [u8]> {
	fields
		.iter()
		.filter(move |(field, _)| field.eq_ignore_ascii_case(name))
		.map(|(_, value)| value.as_slice())
}

/// The host a `Host` value names; a port is checked and dropped.
/// The host and the port, as written, of a `Host` value; the port is not read yet.
fn split_host(value: &[u8]) -> Option<(&str, Option<&str>)> {
	let text = std::str::from_utf8(value).ok()?;
	if text.starts_with('[') {
		let end = text.find(']')? + 1;
		let (host, rest) = text.split_at_checked(end)?;
		match rest.strip_prefix(':') {
			Some(port) => Some((host, Some(port))),
			None if rest.is_empty() => Some((host, None)),
			None => None,
		}
	} else {
		match text.split_once(':') {
			Some((host, port)) => Some((host, Some(port))),
			None => Some((text, None)),
		}
	}
}

pub(crate) fn host_of(value: &[u8]) -> Option<Host> {
	let (host, port) = split_host(value)?;
	if port.is_some_and(|port| parse_port(port).is_none()) {
		return None;
	}
	normalise_host(host).ok()
}

/// The port of a `Host` value, when it names one: a number from 1 to 65535.
pub(crate) fn port_of(value: &[u8]) -> Option<u16> {
	let (_, port) = split_host(value)?;
	parse_port(port?).filter(|port| *port != 0)
}

/// Checks a split head.
///
/// # Errors
///
/// The first of the fixed refusals that applies.
pub fn check(raw: Raw) -> Result<Head, Refusal> {
	check_line_ends(&raw.bytes).map_err(|_| malformed())?;
	let folded = raw
		.bytes
		.split(|b| *b == b'\n')
		.skip(1)
		.any(|line| line.starts_with(b" ") || line.starts_with(b"\t"));
	if folded {
		return Err(malformed());
	}
	if raw.fields.iter().any(|(name, _)| underscored_framing(name)) {
		return Err(malformed());
	}
	if same_method(&raw.method, "CONNECT") {
		return Err(Refusal::new("core.connect", 400));
	}
	let target = path::parse(&raw.target)?;
	if target.raw_path == "*" && !same_method(&raw.method, "OPTIONS") {
		return Err(malformed());
	}
	let bad_host = || Refusal::new("core.host-malformed", 400);
	let hosts: Vec<&[u8]> = values(&raw.fields, "host").collect();
	let host = hosts.first().map(|value| value.to_vec());
	if hosts.len() > 1 || (host.is_none() && !raw.http10) {
		return Err(bad_host());
	}
	if host.as_deref().is_some_and(|h| host_of(h).is_none()) {
		return Err(bad_host());
	}
	let lines: Vec<httparse::Header<'_>> = raw
		.fields
		.iter()
		.map(|(name, value)| httparse::Header { name, value })
		.collect();
	check_body_length(&lines, raw.http10).map_err(|_| malformed())?;
	let tokens = connection_tokens(&lines).map_err(|_| malformed())?;
	// A `Connection` that names a header the filter depends on or writes cannot be honoured without the upstream and the
	// filter reading the message differently, so it is refused whatever the policy says.
	if tokens
		.iter()
		.any(|token| FILTER_HEADERS.contains(&header_key(token).as_str()))
	{
		return Err(malformed());
	}
	let body = if values(&raw.fields, "transfer-encoding").next().is_some() {
		Body::Chunked
	} else {
		values(&raw.fields, "content-length")
			.next()
			.and_then(|v| std::str::from_utf8(v).ok())
			.and_then(|v| v.parse().ok())
			.map_or(Body::None, Body::Length)
	};
	let expects: Vec<&[u8]> = values(&raw.fields, "expect").collect();
	let expect_continue = !expects.is_empty() && !raw.http10;
	if expects
		.iter()
		.any(|value| !value.eq_ignore_ascii_case(b"100-continue"))
	{
		return Err(Refusal::new("core.expect", 417));
	}
	let asks = !raw.http10 && tokens.iter().any(|t| t.eq_ignore_ascii_case("upgrade"));
	let upgrade = if asks {
		upgrade_names(values(&raw.fields, "upgrade"))?
	} else {
		Vec::new()
	};
	if !upgrade.is_empty() && !matches!(body, Body::None | Body::Length(0)) {
		return Err(malformed());
	}
	Ok(Head {
		method: raw.method,
		target,
		http10: raw.http10,
		host,
		body,
		expect_continue,
		upgrade,
		consumed: raw.bytes.len(),
		fields: raw.fields,
	})
}

/// `read` and `check` in one.
///
/// # Errors
///
/// As the two of them.
pub fn parse(
	buf: &[u8],
	max_head: Option<usize>,
	max_headers: Option<usize>,
) -> Result<Option<Head>, Refusal> {
	read(buf, max_head, max_headers)?.map(check).transpose()
}

#[cfg(test)]
#[path = "head_tests.rs"]
mod tests;
