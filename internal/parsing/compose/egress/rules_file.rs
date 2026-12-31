//! The rules file a generated proxy reads: its header, its listener, and one
//! line for each destination the service may reach.
//!
//! A `host:` entry becomes `allow` lines. A `tcp:` entry written with an
//! address becomes a `forward` line, which needs no lookup. A `tcp:` entry
//! written with a name becomes a `fixed` line once its addresses are known;
//! until then it is left out, so the text written at load time does not
//! depend on the resolver. A `private: true` entry carries the word `private`
//! on its line, and a file with a `tcp:` line marked so is version 3.

use std::collections::{HashMap, HashSet};
use std::net::IpAddr;

use podup_egress::address::{admit, lifted_for_private, Denied};
use podup_egress::rules::{normalise_host, Host, Rules};

use crate::compose::resolve::egress::split_tcp;
use crate::compose::types::service::EgressRule;
use crate::error::{ComposeError, Result};

/// The port the proxy listens on for HTTP and HTTPS clients.
pub(super) const LISTEN: u16 = 3128;

/// The ports a `host:` entry allows when it names none.
const DEFAULT_PORTS: [u16; 1] = [443];

/// The addresses a `tcp:` name resolved to, by name and port.
pub(crate) type Targets = HashMap<(String, u16), Vec<IpAddr>>;

/// The rules text written at load time: `tcp:` names are left out, because
/// their addresses are looked up at `up`.
pub(super) fn rules_file(service: &str, rules: &[EgressRule]) -> Result<String> {
	rules_file_with(service, rules, &Targets::new())
}

/// The rules text with the addresses of each `tcp:` name. A name without an
/// entry in `targets` is left out. `service` names the owner in the errors.
pub(crate) fn rules_file_with(
	service: &str,
	rules: &[EgressRule],
	targets: &Targets,
) -> Result<String> {
	let mut body = String::new();
	// Version 2 unless a forward or fixed line carries the word `private`.
	let mut version = 2;
	let mut seen = HashSet::new();
	let mut tcp_ports: Vec<(u16, usize)> = Vec::new();
	// One destination per normalised name and port: the addresses it resolved to,
	// whether it is private, and the entry that declared it first.
	let mut seen_tcp: HashMap<(String, u16), (Option<String>, bool, usize)> = HashMap::new();
	for (index, rule) in rules.iter().enumerate() {
		let private = rule.private;
		if let Some(host) = &rule.host {
			// The host goes into a directive as it is written, so it must be one
			// host the proxy reads as a whole: no blank, no line break, no word.
			let body_host = host.strip_prefix("*.").unwrap_or(host);
			if normalise_host(body_host).is_err() {
				return Err(unsupported(
					service,
					&format!("host entry {} is not a host name or address", index + 1),
				));
			}
			refuse_literal(service, host, private)?;
			let ports = if rule.ports.is_empty() {
				DEFAULT_PORTS.as_slice()
			} else {
				rule.ports.as_slice()
			};
			for port in ports {
				push_once(
					&mut body,
					&mut seen,
					format!("allow {host} {port}{}\n", mark(private)),
				);
			}
		} else if let Some(tcp) = &rule.tcp {
			let (host, port) = split_tcp(tcp)
				.ok_or_else(|| unsupported(service, "tcp entry must be host:port"))?;
			let port = port
				.parse::<u16>()
				.map_err(|_| unsupported(service, "tcp entry has an invalid port"))?;
			let destination = normalise_host(host).map_err(|_| {
				unsupported(service, "tcp entry host is not a host name or address")
			})?;
			refuse_literal(service, host, private)?;
			// A name is compared in its normalised form, so case and a trailing dot
			// do not make it a second destination. The same name with the same
			// addresses and the same mark is one line; the same name with other
			// addresses collides, and a mark on one entry only is an error.
			let (key, fixed) = match &destination {
				Host::Name(name) => (
					name.clone(),
					targets.get(&(name.clone(), port)).map(|addresses| {
						addresses
							.iter()
							.map(IpAddr::to_string)
							.collect::<Vec<_>>()
							.join(" ")
					}),
				),
				Host::Address(address) => (address.to_string(), None),
			};
			match seen_tcp.get(&(key.clone(), port)) {
				Some((_, earlier_private, earlier)) if *earlier_private != private => {
					return Err(unsupported(
						service,
						&format!(
							"tcp entries {} and {} name the same destination, one of them private; keep one",
							earlier + 1,
							index + 1
						),
					))
				}
				Some((previous, _, _)) if *previous == fixed => continue,
				Some(_) => {
					return Err(unsupported(
						service,
						&format!(
							"tcp entry {} resolves to other addresses than an earlier entry for {key} on port {port}",
							index + 1
						),
					))
				}
				None => {}
			}
			seen_tcp.insert((key, port), (fixed.clone(), private, index));
			if port == LISTEN {
				return Err(unsupported(
					service,
					&format!(
						"tcp entry {} uses port {LISTEN}, which is reserved for the proxy; \
						 only one TCP destination can use a port",
						index + 1
					),
				));
			}
			if let Some((_, previous)) = tcp_ports.iter().find(|(other, _)| *other == port) {
				return Err(unsupported(
					service,
					&format!(
						"tcp entries {} and {} collide on port {port}; only one TCP \
						 destination can use a port",
						previous + 1,
						index + 1
					),
				));
			}
			tcp_ports.push((port, index));
			match (&destination, fixed) {
				(Host::Name(name), Some(joined)) => {
					let line = format!("fixed {port} {name} {port} {joined}{}\n", mark(private));
					if private {
						version = 3;
					}
					push_once(&mut body, &mut seen, line);
				}
				(Host::Name(_), None) => {}
				(Host::Address(_), _) => {
					if private {
						version = 3;
					}
					push_once(
						&mut body,
						&mut seen,
						format!("forward {port} {host} {port}{}\n", mark(private)),
					);
				}
			}
		}
	}
	let text = format!("podup-egress {version}\nlisten {LISTEN}\n{body}");
	Rules::parse(&text).map_err(|error| unsupported(service, &error.to_string()))?;
	Ok(text)
}

/// The text as the pinned proxy must read it: refused when it is a newer
/// rules version than `PROXY_RULES_VERSION`.
pub(crate) fn checked_for_proxy(service: &str, text: String) -> Result<String> {
	proxy_reads(service, &text, super::PROXY_RULES_VERSION)?;
	Ok(text)
}

/// Refuses `text` when its header names a version above `newest`.
pub(super) fn proxy_reads(service: &str, text: &str, newest: u8) -> Result<()> {
	let version: u8 = text
		.lines()
		.next()
		.and_then(|line| line.strip_prefix("podup-egress "))
		.and_then(|v| v.parse().ok())
		.unwrap_or(0);
	if version > newest {
		return Err(unsupported(
			service,
			"tcp with private: true needs a newer egress proxy than the one this podup starts; use host: with private: true",
		));
	}
	Ok(())
}

/// The word that marks a line private, with its space, or nothing.
fn mark(private: bool) -> &'static str {
	if private {
		" private"
	} else {
		""
	}
}

/// The `tcp:` names of a list, as `(name, port, private)` in file order, without
/// repeats. A name declared twice keeps the mark of its first entry; the writer
/// refuses the other mark.
pub(crate) fn tcp_names(rules: &[EgressRule]) -> Vec<(String, u16, bool)> {
	let mut names: Vec<(String, u16, bool)> = Vec::new();
	for rule in rules {
		let Some(tcp) = rule.tcp.as_deref() else {
			continue;
		};
		let Some((host, port)) = split_tcp(tcp) else {
			continue;
		};
		let (Ok(Host::Name(name)), Ok(port)) = (normalise_host(host), port.parse::<u16>()) else {
			continue;
		};
		if !names
			.iter()
			.any(|(other, other_port, _)| *other == name && *other_port == port)
		{
			names.push((name, port, rule.private));
		}
	}
	names
}

/// Refuse a literal address the proxy never connects to. A rule for such an
/// address could not pass, so the declaration names the reason when it is read,
/// rather than loading a rule that is dead. A reason the mark lifts is named
/// with the way out, when the entry is not marked.
fn refuse_literal(service: &str, written: &str, private: bool) -> Result<()> {
	let Ok(Host::Address(address)) = normalise_host(written) else {
		return Ok(());
	};
	if let Err(Denied::Address(reason)) = admit(&[address], private) {
		let way_out = if !private && lifted_for_private(reason) {
			"; set private: true on this entry to allow it"
		} else {
			""
		};
		return Err(unsupported(
			service,
			&format!(
				"address {written} is refused by the proxy ({}), so a rule for it could not pass{way_out}",
				reason.as_str()
			),
		));
	}
	Ok(())
}

/// Append a line unless the same line is already in the text.
fn push_once(text: &mut String, seen: &mut HashSet<String>, line: String) {
	if seen.insert(line.clone()) {
		text.push_str(&line);
	}
}

/// The error for a service whose list cannot become a rules file.
fn unsupported(service: &str, reason: &str) -> ComposeError {
	ComposeError::Unsupported(format!(
		"service '{}' x-podup-egress: {reason}",
		crate::error::sanitize_name(service)
	))
}
