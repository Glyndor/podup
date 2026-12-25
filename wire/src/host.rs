//! A host as a client names it, and a port number: read one way by every proxy.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

const MAX_HOST_BYTES: usize = 253;
const MAX_LABEL_BYTES: usize = 63;

/// A host as a client names it, after normalising.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Host {
	/// A domain name, lowercased and without a trailing dot.
	Name(String),
	/// An IPv4 or IPv6 address.
	Address(IpAddr),
}

/// Why a host was refused before any rule was looked at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostError {
	/// The host was empty once the trailing dot was removed.
	Empty,
	/// The host was longer than 253 bytes.
	TooLong,
	/// A label was empty, too long, or held a character that is not allowed.
	BadLabel,
	/// The last label is all digits or starts with `0x`, an address in an old notation.
	NumericLabel,
	/// The text looked like an IPv6 address but did not parse as one.
	BadAddress,
}

/// Turn a host as a client wrote it into a `Host`, or say why it cannot be one.
pub fn normalise_host(raw: &str) -> Result<Host, HostError> {
	if let Some(inner) = raw
		.strip_prefix('[')
		.and_then(|rest| rest.strip_suffix(']'))
	{
		return parse_ipv6(inner);
	}
	if !raw.contains('[') && raw.contains(':') {
		return parse_ipv6(raw);
	}
	let trimmed = raw.strip_suffix('.').unwrap_or(raw);
	if trimmed.is_empty() {
		return Err(HostError::Empty);
	}
	if trimmed.len() > MAX_HOST_BYTES {
		return Err(HostError::TooLong);
	}
	if let Ok(v4) = trimmed.parse::<Ipv4Addr>() {
		return Ok(Host::Address(IpAddr::V4(v4)));
	}
	if !trimmed.split('.').all(valid_label) {
		return Err(HostError::BadLabel);
	}
	let last = trimmed.rsplit('.').next().unwrap_or(trimmed);
	if is_numeric_label(last) {
		return Err(HostError::NumericLabel);
	}
	Ok(Host::Name(trimmed.to_ascii_lowercase()))
}

/// Parse an IPv6 address, mapping an IPv4-mapped one back to IPv4.
fn parse_ipv6(text: &str) -> Result<Host, HostError> {
	match text.parse::<Ipv6Addr>() {
		Ok(v6) => {
			let addr = match v6.to_ipv4_mapped() {
				Some(v4) => IpAddr::V4(v4),
				None => IpAddr::V6(v6),
			};
			Ok(Host::Address(addr))
		}
		Err(_) => Err(HostError::BadAddress),
	}
}

/// True when a label is 1 to 63 ASCII letters, digits, `-` or `_`, not starting or ending with `-`.
fn valid_label(label: &str) -> bool {
	let bytes = label.as_bytes();
	(1..=MAX_LABEL_BYTES).contains(&bytes.len())
		&& bytes
			.iter()
			.all(|b| b.is_ascii_alphanumeric() || *b == b'-' || *b == b'_')
		&& !label.starts_with('-')
		&& !label.ends_with('-')
}

/// True when a label would be read as a number by some resolvers.
fn is_numeric_label(label: &str) -> bool {
	let all_digits = !label.is_empty() && label.bytes().all(|b| b.is_ascii_digit());
	all_digits || label.starts_with("0x") || label.starts_with("0X")
}

/// Read a port: a whole number from 1 to 65535, or `None` when the text is not one.
pub fn parse_port(text: &str) -> Option<u16> {
	if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
		return None;
	}
	text.parse::<u16>().ok().filter(|port| *port != 0)
}

#[cfg(test)]
#[path = "host_tests.rs"]
mod tests;
