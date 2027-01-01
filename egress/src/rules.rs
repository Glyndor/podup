//! The rules a proxy enforces, read from one file: the port it listens on and the hosts and ports it lets through.

use std::fmt;
use std::net::IpAddr;
// The bounds tests reach this name through `use super::*`.
#[cfg(test)]
use std::net::Ipv4Addr;

pub use podup_wire::host::{normalise_host, parse_port, Host, HostError};

use crate::address::{admit, Denied, MAX_ADDRESSES};

const DEFAULT_IDLE_SECS: u64 = 300;
const MAX_IDLE_SECS: u64 = 86_400;
const MAX_TOKEN_LINES: usize = 1024;

const HEADER_REASON: &str =
	"the first line must be: podup-egress 1, podup-egress 2 or podup-egress 3";
const PORT_REASON: &str = "a port must be a number from 1 to 65535";
const HOST_REASON: &str = "the host is not a valid name or address";
const WILDCARD_REASON: &str = "a wildcard needs a host name after *.";
const TAKEN_REASON: &str = "a forward listens on a port that is already taken";

/// A fixed forward (rules version 2): connections to `listen` go to the given
/// addresses on `port`, tried in order. The name is recorded for the log and
/// is never resolved by the proxy; the addresses were looked up when the rules
/// were written, and each one is admitted again when the file is read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FixedForward {
	/// The port the proxy listens on for this forward.
	pub listen: u16,
	/// The name the addresses stand for, lowercased and without a trailing dot.
	pub name: String,
	/// The port the connection goes to on each address.
	pub port: u16,
	/// The addresses, in the order the file gives them.
	pub addresses: Vec<IpAddr>,
	/// True when the line is marked private; then private and shared ranges are allowed and nothing else is.
	pub private: bool,
}

/// A forward: connections to `listen` on the proxy go to `host` on `port`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Forward {
	/// The port the proxy listens on for this forward.
	pub listen: u16,
	/// The host the connection goes to.
	pub host: Host,
	/// The port the connection goes to on that host.
	pub port: u16,
	/// True when the line is marked private; then private and shared ranges are allowed and nothing else is.
	pub private: bool,
}

/// What a matching rule grants.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Permit {
	/// True when a matching rule is marked `private`.
	pub private: bool,
}

/// A line of the rules file that could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RulesError {
	/// The 1-based line number, or 0 when the problem is the file as a whole;
	/// a line 0 error is printed without a line number.
	pub line: usize,
	/// A short English reason.
	pub reason: &'static str,
}

impl fmt::Display for RulesError {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		if self.line == 0 {
			write!(f, "{}", self.reason)
		} else {
			write!(f, "line {}: {}", self.line, self.reason)
		}
	}
}

impl std::error::Error for RulesError {}

/// The parsed rules of one proxy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rules {
	listen: u16,
	idle_secs: u64,
	forwards: Vec<Forward>,
	fixed: Vec<FixedForward>,
	allows: Vec<Allow>,
}

/// The host part of an `allow` line.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Pattern {
	/// One exact domain name.
	Exact(String),
	/// Any name under this domain, never the domain itself.
	Subdomains(String),
	/// One exact address.
	Address(IpAddr),
}

impl Pattern {
	/// True when this pattern covers the given host.
	fn matches(&self, host: &Host) -> bool {
		match (self, host) {
			(Pattern::Exact(name), Host::Name(other)) => name == other,
			(Pattern::Subdomains(suffix), Host::Name(other)) => other
				.strip_suffix(suffix.as_str())
				.and_then(|rest| rest.strip_suffix('.'))
				.is_some_and(|rest| !rest.is_empty()),
			(Pattern::Address(addr), Host::Address(other)) => addr == other,
			_ => false,
		}
	}
}

/// One `allow` line.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Allow {
	pattern: Pattern,
	port: u16,
	private: bool,
}

/// The rules collected line by line, before the whole file is checked.
#[derive(Debug, Default)]
struct Draft {
	version: u8,
	listen: Option<u16>,
	idle_secs: Option<u64>,
	forwards: Vec<(usize, Forward)>,
	fixed: Vec<(usize, FixedForward)>,
	allows: Vec<Allow>,
}

impl Rules {
	/// Read a rules file. Returns the first problem found, with its line number.
	pub fn parse(text: &str) -> Result<Rules, RulesError> {
		let mut draft = Draft::default();
		let mut header_seen = false;
		let mut token_lines = 0usize;
		for (index, raw) in text.lines().enumerate() {
			let number = index + 1;
			let code = raw.split('#').next().unwrap_or(raw);
			let tokens: Vec<&str> = code.split_ascii_whitespace().collect();
			if tokens.is_empty() {
				continue;
			}
			token_lines += 1;
			if token_lines > MAX_TOKEN_LINES {
				return Err(fail(number, "too many lines"));
			}
			if !header_seen {
				draft.version = match tokens.as_slice() {
					["podup-egress", "1"] => 1,
					["podup-egress", "2"] => 2,
					["podup-egress", "3"] => 3,
					_ => return Err(fail(number, HEADER_REASON)),
				};
				header_seen = true;
				continue;
			}
			directive(&mut draft, number, &tokens)?;
		}
		if !header_seen {
			return Err(fail(0, HEADER_REASON));
		}
		let listen = draft.listen.ok_or_else(|| fail(0, "listen is missing"))?;
		let mut forwards: Vec<Forward> = Vec::new();
		let mut fixed: Vec<FixedForward> = Vec::new();
		let mut ports: Vec<u16> = vec![listen];
		for (line, forward) in draft.forwards {
			if ports.contains(&forward.listen) {
				return Err(fail(line, TAKEN_REASON));
			}
			ports.push(forward.listen);
			forwards.push(forward);
		}
		for (line, forward) in draft.fixed {
			if ports.contains(&forward.listen) {
				return Err(fail(line, TAKEN_REASON));
			}
			ports.push(forward.listen);
			fixed.push(forward);
		}
		Ok(Rules {
			listen,
			idle_secs: draft.idle_secs.unwrap_or(DEFAULT_IDLE_SECS),
			forwards,
			fixed,
			allows: draft.allows,
		})
	}

	/// The port the proxy listens on.
	pub fn listen(&self) -> u16 {
		self.listen
	}

	/// How many seconds a connection may stay idle before it is closed.
	pub fn idle_secs(&self) -> u64 {
		self.idle_secs
	}

	/// The forwards declared in the file, in file order.
	pub fn forwards(&self) -> &[Forward] {
		&self.forwards
	}

	/// The fixed forwards declared in the file (rules version 2), in file order.
	pub fn fixed_forwards(&self) -> &[FixedForward] {
		&self.fixed
	}

	/// Whether a connection to `host` on `port` is allowed, and if so whether
	/// it is marked private. `None` means no rule matches.
	pub fn permits(&self, host: &Host, port: u16) -> Option<Permit> {
		let mut found: Option<Permit> = None;
		for allow in self.allows.iter().filter(|allow| allow.port == port) {
			if allow.pattern.matches(host) {
				let private = allow.private || found.is_some_and(|permit| permit.private);
				found = Some(Permit { private });
			}
		}
		found
	}
}

/// Build a `RulesError` for a line.
fn fail(line: usize, reason: &'static str) -> RulesError {
	RulesError { line, reason }
}

/// Apply one line with tokens after the header to the draft.
fn directive(draft: &mut Draft, line: usize, tokens: &[&str]) -> Result<(), RulesError> {
	match tokens[0] {
		"listen" => {
			expect_words(tokens, 2, line)?;
			let port = parse_port(tokens[1]).ok_or_else(|| fail(line, PORT_REASON))?;
			if draft.listen.is_some() {
				return Err(fail(line, "listen is given twice"));
			}
			draft.listen = Some(port);
			Ok(())
		}
		"idle" => {
			expect_words(tokens, 2, line)?;
			let secs = parse_idle(tokens[1])
				.ok_or_else(|| fail(line, "idle must be a number of seconds from 1 to 86400"))?;
			if draft.idle_secs.is_some() {
				return Err(fail(line, "idle is given twice"));
			}
			draft.idle_secs = Some(secs);
			Ok(())
		}
		"allow" => {
			if !(3..=4).contains(&tokens.len()) {
				return Err(fail(line, "wrong number of words"));
			}
			let pattern = parse_pattern(tokens[1]).map_err(|reason| fail(line, reason))?;
			let port = parse_port(tokens[2]).ok_or_else(|| fail(line, PORT_REASON))?;
			let private = match tokens.get(3) {
				None => false,
				Some(&"private") => true,
				Some(_) => {
					return Err(fail(
						line,
						"the only word allowed after the port is: private",
					))
				}
			};
			draft.allows.push(Allow {
				pattern,
				port,
				private,
			});
			Ok(())
		}
		"fixed" => {
			if draft.version < 2 {
				return Err(fail(line, "fixed needs the rules version 2"));
			}
			let private = tokens.last() == Some(&"private");
			if private && draft.version < 3 {
				return Err(fail(line, "private on a fixed needs the rules version 3"));
			}
			let words = if private {
				&tokens[..tokens.len() - 1]
			} else {
				tokens
			};
			if words.len() < 5 {
				return Err(fail(line, "wrong number of words"));
			}
			let listen = parse_port(words[1]).ok_or_else(|| fail(line, PORT_REASON))?;
			let name = match normalise_host(words[2]) {
				Ok(Host::Name(name)) => name,
				_ => return Err(fail(line, "fixed takes a host name, then addresses")),
			};
			let port = parse_port(words[3]).ok_or_else(|| fail(line, PORT_REASON))?;
			let mut addresses = Vec::with_capacity(words.len() - 4);
			for token in &words[4..] {
				match normalise_host(token) {
					Ok(Host::Address(address)) => addresses.push(address),
					_ => return Err(fail(line, "fixed takes addresses after the port")),
				}
			}
			if addresses.len() > MAX_ADDRESSES {
				return Err(fail(line, "fixed takes at most 16 addresses"));
			}
			if let Err(Denied::Address(reason)) = admit(&addresses, private) {
				return Err(fail(line, reason.as_str()));
			}
			draft.fixed.push((
				line,
				FixedForward {
					listen,
					name,
					port,
					addresses,
					private,
				},
			));
			Ok(())
		}
		"forward" => {
			if !(4..=5).contains(&tokens.len()) {
				return Err(fail(line, "wrong number of words"));
			}
			let private = match tokens.get(4) {
				None => false,
				Some(word) => {
					if draft.version < 3 {
						return Err(fail(line, "private on a forward needs the rules version 3"));
					}
					if *word != "private" {
						return Err(fail(
							line,
							"the only word allowed after the port is: private",
						));
					}
					true
				}
			};
			let listen = parse_port(tokens[1]).ok_or_else(|| fail(line, PORT_REASON))?;
			if tokens[2].starts_with('*') {
				return Err(fail(line, "forward takes one host, not a wildcard"));
			}
			let host = normalise_host(tokens[2]).map_err(|_| fail(line, HOST_REASON))?;
			let port = parse_port(tokens[3]).ok_or_else(|| fail(line, PORT_REASON))?;
			draft.forwards.push((
				line,
				Forward {
					listen,
					host,
					port,
					private,
				},
			));
			Ok(())
		}
		_ => Err(fail(line, "unknown directive")),
	}
}

/// Refuse a directive that does not have exactly `count` words.
fn expect_words(tokens: &[&str], count: usize, line: usize) -> Result<(), RulesError> {
	if tokens.len() == count {
		Ok(())
	} else {
		Err(fail(line, "wrong number of words"))
	}
}

/// Read an idle timeout: a whole number of seconds from 1 to 86400.
fn parse_idle(text: &str) -> Option<u64> {
	if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
		return None;
	}
	text.parse::<u64>()
		.ok()
		.filter(|secs| (1..=MAX_IDLE_SECS).contains(secs))
}

/// Read the host of an `allow` line: `*.name`, or anything `normalise_host` accepts.
fn parse_pattern(token: &str) -> Result<Pattern, &'static str> {
	if let Some(rest) = token.strip_prefix("*.") {
		return match normalise_host(rest) {
			Ok(Host::Name(name)) => Ok(Pattern::Subdomains(name)),
			_ => Err(WILDCARD_REASON),
		};
	}
	match normalise_host(token) {
		Ok(Host::Name(name)) => Ok(Pattern::Exact(name)),
		Ok(Host::Address(addr)) => Ok(Pattern::Address(addr)),
		Err(_) => Err(HOST_REASON),
	}
}

#[cfg(test)]
#[path = "rules_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "rules_bounds_tests.rs"]
mod bounds_tests;
#[cfg(test)]
#[path = "rules_fixed_tests.rs"]
mod fixed_tests;
