//! The response head of the upstream: checked like a request head, and its hop headers replaced.

use httparse::Status;
use podup_wire::framing::{check_body_length, check_line_ends, connection_tokens, Bad};

use super::revealing::reveals;
use crate::header::underscored_framing;

/// The most header lines a response may have.
const ROOM: usize = 1024;

/// A response head that was read whole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResponseHead {
	/// The status.
	pub status: u16,
	/// The head to send to the client.
	pub bytes: Vec<u8>,
	/// The body length, when the upstream names one and does not use chunks.
	pub length: Option<u64>,
	/// Whether the status has no body.
	pub no_body: bool,
	/// Whether it switches protocols.
	pub switching: bool,
	/// How many bytes of the buffer were read, interim responses included.
	pub consumed: usize,
}

/// Reads the head at the start of `buf`; interim responses are dropped. `upgrading` holds the protocols that were
/// sent on, empty for an ordinary request. `Ok(None)` means more bytes are needed.
///
/// # Errors
///
/// When the head is over `max` bytes, is not valid, frames its body in two ways, carries a length or a coding on an
/// informational response or a 204, or switches to a protocol that was not asked for or without `Connection: upgrade`.
pub fn parse(
	buf: &[u8],
	max: Option<usize>,
	upgrading: &[String],
) -> Result<Option<ResponseHead>, Bad> {
	let mut at = 0;
	loop {
		let rest = buf.get(at..).unwrap_or_default();
		let mut space = vec![httparse::EMPTY_HEADER; ROOM];
		let mut response = httparse::Response::new(&mut space);
		let end = match response.parse(rest) {
			Ok(Status::Complete(end)) => end,
			Ok(Status::Partial) if max.is_none_or(|max| buf.len() < max) => return Ok(None),
			_ => return Err(Bad),
		};
		if max.is_some_and(|max| at + end > max) {
			return Err(Bad);
		}
		let head = rest.get(..end).ok_or(Bad)?;
		check_line_ends(head)?;
		let folded = head
			.split(|b| *b == b'\n')
			.skip(1)
			.any(|line| line.starts_with(b" ") || line.starts_with(b"\t"));
		if folded {
			return Err(Bad);
		}
		let status = response.code.ok_or(Bad)?;
		let http10 = response.version == Some(0);
		let reason = response.reason.unwrap_or_default();
		let fields = &*response.headers;
		// A framing header spelt with `_` is refused: the filter and a client-side reader could frame it differently.
		if fields.iter().any(|f| underscored_framing(f.name)) {
			return Err(Bad);
		}
		// Interim responses are checked like the final one before they are dropped.
		check_body_length(fields, http10)?;
		let tokens = connection_tokens(fields)?;
		// Informational responses and 204 have no body and no framing: a length or a coding on them is refused.
		let framed = fields.iter().any(|f| {
			f.name.eq_ignore_ascii_case("content-length")
				|| f.name.eq_ignore_ascii_case("transfer-encoding")
		});
		if (status < 200 || status == 204) && framed {
			return Err(Bad);
		}
		if status < 200 && status != 101 {
			at += end;
			continue;
		}
		let named = |name: &'static str| {
			fields
				.iter()
				.filter(move |f| f.name.eq_ignore_ascii_case(name))
				.filter_map(|f| std::str::from_utf8(f.value).ok())
		};
		let switching = status == 101;
		if switching {
			// A switch is only complete when the response itself says so; the serializer writes the token either way.
			if !tokens.iter().any(|t| t.eq_ignore_ascii_case("upgrade")) {
				return Err(Bad);
			}
			let mut protocols = named("upgrade").flat_map(|v| v.split(',')).peekable();
			let asked = |p: &str| upgrading.iter().any(|u| u.eq_ignore_ascii_case(p.trim()));
			if protocols.peek().is_none() || !protocols.all(asked) {
				return Err(Bad);
			}
		}
		let chunked = named("transfer-encoding").next().is_some();
		let length = named("content-length")
			.next()
			.filter(|_| !chunked)
			.and_then(|v| v.parse().ok());
		let mut bytes = format!("HTTP/1.1 {status} {reason}\r\n").into_bytes();
		for field in fields {
			let low = field.name.to_ascii_lowercase();
			let listed = tokens.iter().any(|t| t.eq_ignore_ascii_case(&low));
			// `Upgrade` is kept only on a switching response; anywhere else it is hop-by-hop like the other listed names.
			// A header that names the software is dropped from every answer, and nothing turns that off.
			if low == "connection"
				|| low == "keep-alive"
				|| (listed && (low != "upgrade" || !switching))
				|| reveals(field.name)
			{
				continue;
			}
			bytes.extend_from_slice(field.name.as_bytes());
			bytes.extend_from_slice(b": ");
			bytes.extend_from_slice(field.value);
			bytes.extend_from_slice(b"\r\n");
		}
		let connection = if switching { "upgrade" } else { "close" };
		bytes.extend_from_slice(format!("Connection: {connection}\r\n\r\n").as_bytes());
		return Ok(Some(ResponseHead {
			status,
			bytes,
			length,
			no_body: status == 204 || status == 304,
			switching,
			consumed: at + end,
		}));
	}
}

#[cfg(test)]
#[path = "response_tests.rs"]
mod tests;
