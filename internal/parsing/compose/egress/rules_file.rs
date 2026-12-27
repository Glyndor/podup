//! The rules file a generated proxy reads: its header, its listener, and one
//! line for each destination the service may reach.
//!
//! A `host:` entry becomes `allow` lines. A `tcp:` entry written with an
//! address becomes a `forward` line, which needs no lookup. A `tcp:` entry
//! written with a name becomes a `fixed` line once its addresses are known;
//! until then it is left out, so the text written at load time does not
//! depend on the resolver.

use std::collections::{HashMap, HashSet};
use std::net::IpAddr;

use podup_egress::address::{admit, Denied};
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
	let mut text = format!("podup-egress 2\nlisten {LISTEN}\n");
	let mut seen = HashSet::new();
	let mut tcp_ports: Vec<(u16, usize)> = Vec::new();
	// One destination per normalised name and port: the addresses it resolved to.
	let mut seen_tcp: HashMap<(String, u16), Option<String>> = HashMap::new();
	for (index, rule) in rules.iter().enumerate() {
		if let Some(host) = &rule.host {
			// The host goes into a directive as it is written, so it must be one
			// host the proxy reads as a whole: no blank, no line break, no word.
			let body = host.strip_prefix("*.").unwrap_or(host);
			if normalise_host(body).is_err() {
				return Err(unsupported(
					service,
					&format!("host entry {} is not a host name or address", index + 1),
				));
			}
			refuse_literal(service, host)?;
			let ports = if rule.ports.is_empty() {
				DEFAULT_PORTS.as_slice()
			} else {
				rule.ports.as_slice()
			};
			for port in ports {
				push_once(&mut text, &mut seen, format!("allow {host} {port}\n"));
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
			refuse_literal(service, host)?;
			// A name is compared in its normalised form, so case and a trailing dot
			// do not make it a second destination. The same name with the same
			// addresses is one line; the same name with other addresses collides.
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
				Some(previous) if *previous == fixed => continue,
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
			seen_tcp.insert((key, port), fixed.clone());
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
					let line = format!("fixed {port} {name} {port} {joined}\n");
					push_once(&mut text, &mut seen, line);
				}
				(Host::Name(_), None) => {}
				(Host::Address(_), _) => push_once(
					&mut text,
					&mut seen,
					format!("forward {port} {host} {port}\n"),
				),
			}
		}
	}
	Rules::parse(&text).map_err(|error| unsupported(service, &error.to_string()))?;
	Ok(text)
}

/// The `tcp:` names of a list, as `(name, port)` pairs in file order, without repeats.
pub(crate) fn tcp_names(rules: &[EgressRule]) -> Vec<(String, u16)> {
	let mut names: Vec<(String, u16)> = Vec::new();
	for tcp in rules.iter().filter_map(|rule| rule.tcp.as_deref()) {
		let Some((host, port)) = split_tcp(tcp) else {
			continue;
		};
		let (Ok(Host::Name(name)), Ok(port)) = (normalise_host(host), port.parse::<u16>()) else {
			continue;
		};
		if !names.contains(&(name.clone(), port)) {
			names.push((name, port));
		}
	}
	names
}

/// Refuse a literal address the proxy never connects to. A rule for such an
/// address could not pass, so the declaration names the reason when it is read,
/// rather than loading a rule that is dead.
fn refuse_literal(service: &str, written: &str) -> Result<()> {
	let Ok(Host::Address(address)) = normalise_host(written) else {
		return Ok(());
	};
	if let Err(Denied::Address(reason)) = admit(&[address], false) {
		return Err(unsupported(
			service,
			&format!(
				"address {written} is refused by the proxy ({}), so a rule for it could not pass",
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
