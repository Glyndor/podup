//! The checks on a request head that decide where its body ends. Two programs that read the same head differently is how one request hides another, so anything that could be read two ways is refused.

/// The head could be read in more than one way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bad;

/// Refuse a request whose body length the destination could read in more than one way. The proxy passes the body on without reading it, so the destination must read its length in one way only: one plain Content-Length, or one chunked Transfer-Encoding on an HTTP/1.1 request, never both. Any other coding or a repeated header is refused too.
pub fn check_body_length(fields: &[httparse::Header<'_>], http10: bool) -> Result<(), Bad> {
	let lengths = named_values(fields, "content-length");
	let codings = named_values(fields, "transfer-encoding");
	if lengths.len() > 1 || codings.len() > 1 {
		return Err(Bad);
	}
	match (lengths.first(), codings.first()) {
		(Some(_), Some(_)) => Err(Bad),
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
fn check_length_value(value: &[u8]) -> Result<(), Bad> {
	let text = std::str::from_utf8(value).map_err(|_| Bad)?;
	let plain = !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
	if plain && text.parse::<u64>().is_ok() {
		Ok(())
	} else {
		Err(Bad)
	}
}

/// A Transfer-Encoding must be exactly `chunked`, without regard to case, and an HTTP/1.0 request has no chunked body.
fn check_coding(value: &[u8], http10: bool) -> Result<(), Bad> {
	let text = std::str::from_utf8(value).map_err(|_| Bad)?;
	if http10 || !text.eq_ignore_ascii_case("chunked") {
		Err(Bad)
	} else {
		Ok(())
	}
}

/// Refuse a head with a line end that is not CRLF, a carriage return at the very end, a NUL byte, or an empty first
/// line.
pub fn check_line_ends(head: &[u8]) -> Result<(), Bad> {
	if head.starts_with(b"\r\n") || head.contains(&0) {
		return Err(Bad);
	}
	let mut previous: Option<u8> = None;
	for &byte in head {
		match (previous, byte) {
			(_, b'\n') if previous != Some(b'\r') => return Err(Bad),
			(Some(b'\r'), next) if next != b'\n' => return Err(Bad),
			_ => {}
		}
		previous = Some(byte);
	}
	if previous == Some(b'\r') {
		return Err(Bad);
	}
	Ok(())
}

/// The header names listed in the `Connection` headers of the client. A token that names a body length header is refused, because dropping that header would leave the body with no stated length.
pub fn connection_tokens<'a>(fields: &[httparse::Header<'a>]) -> Result<Vec<&'a str>, Bad> {
	let mut tokens: Vec<&'a str> = Vec::new();
	for field in fields
		.iter()
		.filter(|field| field.name.eq_ignore_ascii_case("connection"))
	{
		let text = std::str::from_utf8(field.value).map_err(|_| Bad)?;
		tokens.extend(
			text.split(',')
				.map(|token| token.trim_matches(|c| c == ' ' || c == '\t'))
				.filter(|token| !token.is_empty()),
		);
	}
	if tokens.iter().any(|token| names_body_length(token)) {
		return Err(Bad);
	}
	Ok(tokens)
}

/// True when a `Connection` token names a header that states the body length.
fn names_body_length(token: &str) -> bool {
	token.eq_ignore_ascii_case("content-length") || token.eq_ignore_ascii_case("transfer-encoding")
}

#[cfg(test)]
#[path = "framing_tests.rs"]
mod tests;
