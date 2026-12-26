//! `private_port_published`: a port a service declares private, published on
//! the host anyway. The declarations are explicit: the top-level
//! `x-podup-private-ports` extension maps a service name to a list of
//! `PORT/PROTOCOL` strings. Nothing is inferred from image names or from
//! conventional port numbers.

use podup::compose::types::{ComposeFile, PortMapping, Service};
use podup::ports::parse_ports;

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

enum Publication {
	Published(String),
	Unreadable(String),
}

/// Parse `PORT/PROTOCOL`. Only digits for the port, from 1 to 65535, and the
/// protocols `tcp` or `udp`, in any letter case; anything else is `None`.
fn parse_declaration(text: &str) -> Option<Declared> {
	let (port, protocol) = text.split_once('/')?;
	if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
		return None;
	}
	let port: u16 = port.parse().ok()?;
	if port == 0 {
		return None;
	}
	// The protocol is case-insensitive, as a port's protocol is elsewhere in
	// the file (`9000/TCP` is `9000/tcp`).
	let protocol = match protocol.to_ascii_lowercase().as_str() {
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

/// How one `ports:` entry publishes the declared port, when it does. Every
/// entry under `ports:` is a publication on the host, whatever its host
/// address; `expose:` is never read here.
fn publication_of(port: &PortMapping, declared: &Declared) -> Option<Publication> {
	// The long form's protocol is case-insensitive too, as the declaration's is:
	// `protocol: TCP` is read as `tcp` before the port is parsed.
	let mut port = port.clone();
	if let PortMapping::Long {
		protocol: Some(protocol),
		..
	} = &mut port
	{
		*protocol = protocol.to_ascii_lowercase();
	}
	let port = &port;
	let parsed = match parse_ports(std::slice::from_ref(port)) {
		Ok(parsed) => parsed,
		Err(_) => {
			return Some(Publication::Unreadable(format!(
				"the `ports` entry {}",
				match port {
					PortMapping::Short(spec) => format!("\"{}\"", podup::ui::sanitize_cell(spec)),
					PortMapping::Long { target, .. } => format!("with target {target}"),
				}
			)))
		}
	};
	let matched = parsed.iter().find(|parsed| {
		parsed.container_port == declared.port
			&& parsed.protocol.eq_ignore_ascii_case(declared.protocol)
	})?;
	let entry = match port {
		PortMapping::Short(spec) => {
			format!("the `ports` entry \"{}\"", podup::ui::sanitize_cell(spec))
		}
		PortMapping::Long { target, .. } => {
			format!("the long-form `ports` entry with target {target}")
		}
	};
	// Without a host port the engine picks one, so the finding says so: the
	// container port is published, on a host port the operator did not choose.
	Some(Publication::Published(match matched.host_port {
		Some(_) => entry,
		None => format!("{entry}, whose host port the engine assigns"),
	}))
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
/// for a service the file does not define, or a non-mapping extension. A
/// service behind an inactive profile is defined: `written` is the file as
/// written, and it is what names are looked up in.
pub fn check_private_port_published(
	service_name: &str,
	service: &Service,
	file: &ComposeFile,
	written: &ComposeFile,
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
		if !written.services.contains_key(name) {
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
			if let Some(publication) = publication_of(port, declared_port) {
				let reason = match publication {
					Publication::Published(text) => format!(
						"declared private port {} is published on the host by {text}",
						declared_port.text
					),
					Publication::Unreadable(entry) => format!(
						"declared private port {}: {entry} cannot be read, so whether it is published is unknown",
						declared_port.text
					),
				};
				out.push(finding(service_name, CHECK, &reason));
			}
		}
	}
	out
}
