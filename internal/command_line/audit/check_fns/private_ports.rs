//! `private_port_published`: a port a service declares private, published on
//! the host anyway. The declarations are explicit: the top-level
//! `x-podup-private-ports` extension maps a service name to a list of
//! `PORT/PROTOCOL` strings. Nothing is inferred from image names or from
//! conventional port numbers.

use podup::compose::types::{ComposeFile, PortMapping, Service};

use super::{finding, Finding};

/// The top-level extension that carries the declarations.
const EXTENSION: &str = "x-podup-private-ports";

/// The check id the registry and every finding of this check carry.
const CHECK: &str = "private_port_published";

/// One valid declaration: the container port, its protocol, and the text
/// the operator wrote, which the findings quote.
struct Declared {
	port: u16,
	protocol: &'static str,
	text: String,
}

/// Parse `PORT/PROTOCOL`. Only digits for the port, from 1 to 65535, and the
/// lowercase protocols `tcp` or `udp`; anything else is `None`.
fn parse_declaration(text: &str) -> Option<Declared> {
	let (port, protocol) = text.split_once('/')?;
	if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
		return None;
	}
	let port: u16 = port.parse().ok()?;
	if port == 0 {
		return None;
	}
	let protocol = match protocol {
		"tcp" => "tcp",
		"udp" => "udp",
		_ => return None,
	};
	Some(Declared {
		port,
		protocol,
		text: text.to_string(),
	})
}

/// Whether the service is the first one in the file. Findings about the file
/// as a whole (a bad shape, an unknown service) are raised once, under it.
fn is_first_service(file: &ComposeFile, service_name: &str) -> bool {
	file.services
		.keys()
		.next()
		.is_some_and(|first| first == service_name)
}

/// The network mode that shares a namespace the audit cannot resolve, if any.
fn shared_namespace(service: &Service) -> Option<&str> {
	let mode = service.network_mode.as_deref()?;
	let shared = mode == "host" || mode.starts_with("service:") || mode.starts_with("container:");
	shared.then_some(mode)
}

/// Whether a short-form container spec (`9000` or `9000-9010`) covers `port`.
fn covers(container: &str, port: u16) -> bool {
	match container.split_once('-') {
		Some((low, high)) => match (low.parse::<u16>(), high.parse::<u16>()) {
			(Ok(low), Ok(high)) => low <= port && port <= high,
			_ => false,
		},
		None => container.parse::<u16>() == Ok(port),
	}
}

/// How one `ports:` entry publishes the declared port, when it does. Every
/// entry under `ports:` is a publication on the host, whatever its host
/// address; `expose:` is never read here.
fn publication_of(port: &PortMapping, declared: &Declared) -> Option<String> {
	match port {
		PortMapping::Short(spec) => {
			let (body, protocol) = match spec.split_once('/') {
				Some((body, protocol)) => (body, protocol),
				None => (spec.as_str(), "tcp"),
			};
			let container = body.rsplit(':').next().unwrap_or(body);
			(protocol == declared.protocol && covers(container, declared.port))
				.then(|| format!("the `ports` entry \"{spec}\""))
		}
		PortMapping::Long {
			target, protocol, ..
		} => {
			let protocol = protocol.as_deref().unwrap_or("tcp");
			(protocol == declared.protocol && *target == declared.port)
				.then(|| format!("the long-form `ports` entry with target {target}"))
		}
	}
}

/// The describing text of one extension entry, for an invalid-entry finding.
fn describe(entry: &serde_yaml::Value) -> String {
	match entry.as_str() {
		Some(text) => format!("`{text}`"),
		None => "(not a string)".to_string(),
	}
}

/// The entries of one service's declaration list, without exact repeats: a
/// declaration written twice is one declaration, so it raises one finding and
/// not one per repetition. The first occurrence is the one that is kept.
fn unique_entries(entries: &[serde_yaml::Value]) -> Vec<&serde_yaml::Value> {
	let mut out: Vec<&serde_yaml::Value> = Vec::new();
	for entry in entries {
		if !out.contains(&entry) {
			out.push(entry);
		}
	}
	out
}

/// Check one service against the `x-podup-private-ports` declarations.
///
/// Findings: each publication of a declared port on this service's `ports:`
/// (loopback, IPv6 and engine-assigned host ports included), one finding per
/// publication and not one per repeated declaration; a declared port on a
/// service that shares a network namespace, reported as unresolved and never
/// as private; and, once per file, each invalid declaration, a declaration
/// for a service the file does not define, or a non-mapping extension.
pub fn check_private_port_published(
	service_name: &str,
	service: &Service,
	file: &ComposeFile,
) -> Vec<Finding> {
	let Some(extension) = file.extensions.get(EXTENSION) else {
		return Vec::new();
	};
	let first = is_first_service(file, service_name);
	let mut out = Vec::new();
	let Some(map) = extension.as_mapping() else {
		if first {
			out.push(finding(
				service_name,
				CHECK,
				"`x-podup-private-ports` must map each service name to a list of `PORT/PROTOCOL` strings; it is not a mapping",
			));
		}
		return out;
	};
	let mut declared = Vec::new();
	for (key, value) in map {
		let Some(name) = key.as_str() else {
			if first {
				out.push(finding(
					service_name,
					CHECK,
					"`x-podup-private-ports` has a key that is not a service name",
				));
			}
			continue;
		};
		if !file.services.contains_key(name) {
			if first {
				out.push(finding(
					service_name,
					CHECK,
					&format!(
						"`x-podup-private-ports` declares service `{name}`, which the file does not define"
					),
				));
			}
			continue;
		}
		if name != service_name {
			continue;
		}
		let Some(entries) = value.as_sequence() else {
			out.push(finding(
				service_name,
				CHECK,
				&format!("`x-podup-private-ports` entry for `{name}` must be a list of `PORT/PROTOCOL` strings"),
			));
			continue;
		};
		for entry in unique_entries(entries) {
			match entry.as_str().and_then(parse_declaration) {
				Some(valid) => declared.push(valid),
				None => out.push(finding(
					service_name,
					CHECK,
					&format!(
						"`x-podup-private-ports` entry {} for `{name}` is not a `PORT/PROTOCOL` string with a port from 1 to 65535 and protocol tcp or udp",
						describe(entry)
					),
				)),
			}
		}
	}
	let shared = shared_namespace(service);
	for declared_port in &declared {
		if let Some(mode) = shared {
			out.push(finding(
				service_name,
				CHECK,
				&format!(
					"declared private port {} cannot be checked: `network_mode: {mode}` shares a network namespace the audit does not resolve, so privacy is not established",
					declared_port.text
				),
			));
			continue;
		}
		for port in &service.ports {
			if let Some(how) = publication_of(port, declared_port) {
				out.push(finding(
					service_name,
					CHECK,
					&format!(
						"declared private port {} is published on the host by {how}",
						declared_port.text
					),
				));
			}
		}
	}
	out
}
