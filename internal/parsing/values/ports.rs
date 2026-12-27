//! Port mapping parser.
//!
//! Handles all docker-compose port format variants and converts them to
//! libpod `PortMapping` structures.

use serde::Serialize;

use crate::compose::types::{PortMapping, StringOrU16};
use crate::error::{ComposeError, Result};
use crate::errors::clip::clip_for_message as shown;
use crate::libpod::types::container::PortMapping as LibpodPortMapping;

/// A parsed, normalized port binding.
#[derive(Debug, Clone, Serialize)]
pub struct ParsedPort {
	/// Container port number.
	pub container_port: u16,
	/// Protocol (`tcp`, `udp`, `sctp`).
	pub protocol: String,
	/// Host IP (may be empty to mean all interfaces).
	pub host_ip: String,
	/// Host port (`None` means random / ephemeral; `Some(0)` means runtime-assigned).
	pub host_port: Option<u16>,
	/// The first and last port of the host range this entry was expanded from,
	/// when the range publishes one container port (`8000-9000:80`). Each
	/// expanded entry of such a range carries the same bounds and one candidate
	/// host port. The create path publishes one port of the range, so it reads
	/// the bounds from here. Not serialised, so the pod hash is unchanged.
	#[serde(skip)]
	pub host_range: Option<(u16, u16)>,
}

/// Parse all port mappings in a service, expanding ranges.
pub fn parse_ports(ports: &[PortMapping]) -> Result<Vec<ParsedPort>> {
	let mut result = Vec::new();
	for mapping in ports {
		result.extend(parse_one(mapping)?);
		// Each range is capped on its own, but a service can list thousands of
		// ranges: ten thousand `1-1024` entries fit in a small file and expand to
		// ten million mappings. A port number has sixteen bits, so a service that
		// publishes more mappings than there are ports is refused as soon as it
		// crosses the line, before the rest is expanded.
		if result.len() > MAX_EXPANDED_PORTS {
			return Err(ComposeError::InvalidPort(format!(
				"too many published ports (more than {MAX_EXPANDED_PORTS} once ranges are expanded)"
			)));
		}
	}
	Ok(result)
}

/// The most mappings one service may publish once its ranges are expanded.
pub(crate) const MAX_EXPANDED_PORTS: usize = 65_536;

/// Convert parsed ports into libpod `PortMapping` entries for `SpecGenerator`.
pub fn to_libpod(ports: &[ParsedPort]) -> Vec<LibpodPortMapping> {
	ports
		.iter()
		.map(|p| LibpodPortMapping {
			container_port: p.container_port,
			host_port: p.host_port,
			host_ip: if p.host_ip.is_empty() {
				String::new()
			} else {
				p.host_ip.clone()
			},
			protocol: p.protocol.clone(),
			range: None,
		})
		.collect()
}

// ---------------------------------------------------------------------------
// Internal
// ---------------------------------------------------------------------------

fn parse_one(mapping: &PortMapping) -> Result<Vec<ParsedPort>> {
	match mapping {
		PortMapping::Short(s) => parse_short(s),
		PortMapping::Long {
			target,
			published,
			protocol,
			host_ip,
			..
		} => {
			let proto = protocol.clone().unwrap_or_else(|| "tcp".into());
			validate_protocol(&proto, &format!("{target}/{proto}"))?;
			let hip = host_ip.clone().unwrap_or_default();
			let host_ports = published
				.as_ref()
				.map(|p| match p {
					StringOrU16::Number(n) => Ok(vec![port_in_range(*n, &n.to_string())?]),
					StringOrU16::String(s) => published_ports(s),
				})
				.transpose()?;
			let Some(host_ports) = host_ports else {
				// No published port: the container port is exposed and the
				// runtime picks the host port.
				return Ok(vec![ParsedPort {
					container_port: *target,
					protocol: proto,
					host_ip: hip,
					host_port: None,
					host_range: None,
				}]);
			};
			let host_range = published_range(&host_ports, 1);
			Ok(host_ports
				.into_iter()
				.map(|host_port| ParsedPort {
					container_port: *target,
					protocol: proto.clone(),
					host_ip: hip.clone(),
					host_port: Some(host_port),
					host_range,
				})
				.collect())
		}
	}
}

/// The host ports of a long-form `published` value.
///
/// The compose specification lets `published` be a range (`"8080-8090"`), so
/// the value is read as a range when it is one and as a single port
/// otherwise.
fn published_ports(published: &str) -> Result<Vec<u16>> {
	let trimmed = published.trim();
	if trimmed.contains('-') {
		return expand_port_range(trimmed);
	}
	let n: u32 = trimmed.parse().map_err(|_| {
		ComposeError::InvalidPort(format!("invalid published port: {}", shown(published)))
	})?;
	Ok(vec![port_in_range(n, published)?])
}

/// Parse a short-form port string.
///
/// Formats:
/// - `container`
/// - `container/proto`
/// - `host:container`
/// - `host:container/proto`
/// - `ip:host:container` (ip may be IPv4 or `[ipv6]`)
/// - `ip:host:container/proto`
/// - `ip::container` (the host port is picked by the runtime)
/// - `host_start-host_end:container_start-container_end`
/// - `host_start-host_end:container` (every host port publishes that container
///   port)
fn parse_short(s: &str) -> Result<Vec<ParsedPort>> {
	// Split off protocol suffix.
	let (rest, proto) = if let Some(idx) = s.rfind('/') {
		(&s[..idx], s[idx + 1..].to_string())
	} else {
		(s, "tcp".to_string())
	};
	validate_protocol(&proto, s)?;

	// IPv6 form: `[::1]:host:container` or `[::1]:container`.
	if let Some(rest) = rest.strip_prefix('[') {
		let close = rest
			.find(']')
			.ok_or_else(|| ComposeError::InvalidPort(format!("unclosed `[` in {}", shown(s))))?;
		let ip = &rest[..close];
		let after = &rest[close + 1..];
		let after = after.strip_prefix(':').unwrap_or(after);
		return parse_with_ip(ip, after, &proto, s);
	}

	// Count colons to determine format.
	let colon_count = rest.chars().filter(|&c| c == ':').count();

	match colon_count {
		0 => {
			// Just container port (possibly a range).
			let ports = expand_port_range(rest)?;
			Ok(ports
				.into_iter()
				.map(|cp| ParsedPort {
					container_port: cp,
					protocol: proto.clone(),
					host_ip: String::new(),
					host_port: None,
					host_range: None,
				})
				.collect())
		}
		1 => {
			let (left, right) = split_last_colon(rest);
			// An empty host side (`":80"`, or `"${PORT}:80"` with `PORT`
			// unset) leaves the host port to the runtime, like `"80"`.
			if left.is_empty() {
				return Ok(expand_port_range(right)?
					.into_iter()
					.map(|cp| ParsedPort {
						container_port: cp,
						protocol: proto.clone(),
						host_ip: String::new(),
						host_port: None,
						host_range: None,
					})
					.collect());
			}
			let host_ports = expand_port_range(left)?;
			let container_ports = expand_port_range(right)?;
			let host_range = published_range(&host_ports, container_ports.len());
			// A range of host ports with a single container port: every port of
			// the range is published on that container port (`8000-9000:80`).
			let container_ports = if container_ports.len() == 1 && host_ports.len() > 1 {
				vec![container_ports[0]; host_ports.len()]
			} else {
				container_ports
			};
			let host_ports = expand_single_host_port(host_ports, container_ports.len(), s)?;
			if host_ports.len() != container_ports.len() {
				return Err(ComposeError::InvalidPort(format!(
					"port range mismatch: {}",
					shown(s)
				)));
			}
			Ok(host_ports
				.into_iter()
				.zip(container_ports)
				.map(|(hp, cp)| ParsedPort {
					container_port: cp,
					protocol: proto.clone(),
					host_ip: String::new(),
					host_port: Some(hp),
					host_range,
				})
				.collect())
		}
		_ => {
			let parts: Vec<&str> = rest.splitn(3, ':').collect();
			if parts.len() < 3 {
				return Err(ComposeError::InvalidPort(format!(
					"invalid port spec: {}",
					shown(s)
				)));
			}
			parse_with_ip(parts[0], &format!("{}:{}", parts[1], parts[2]), &proto, s)
		}
	}
}

/// Parse the `host[:container]` portion when an explicit IP prefix is present.
fn parse_with_ip(ip: &str, after: &str, proto: &str, full: &str) -> Result<Vec<ParsedPort>> {
	if let Some((left, right)) = after.split_once(':') {
		let container_ports = expand_port_range(right)?;
		// An empty host side means the host port is not given: the port is
		// published on that address, on a port the runtime picks
		// (`127.0.0.1::80`).
		if left.is_empty() {
			return Ok(container_ports
				.into_iter()
				.map(|cp| ParsedPort {
					container_port: cp,
					protocol: proto.to_string(),
					host_ip: ip.to_string(),
					host_port: None,
					host_range: None,
				})
				.collect());
		}
		let host_ports = expand_port_range(left)?;
		let host_range = published_range(&host_ports, container_ports.len());
		// A range of host ports with a single container port: every port of
		// the range is published on that container port (`8000-9000:80`).
		let container_ports = if container_ports.len() == 1 && host_ports.len() > 1 {
			vec![container_ports[0]; host_ports.len()]
		} else {
			container_ports
		};
		let host_ports = expand_single_host_port(host_ports, container_ports.len(), full)?;
		if host_ports.len() != container_ports.len() {
			return Err(ComposeError::InvalidPort(format!(
				"port range mismatch: {}",
				shown(full)
			)));
		}
		Ok(host_ports
			.into_iter()
			.zip(container_ports)
			.map(|(hp, cp)| ParsedPort {
				container_port: cp,
				protocol: proto.to_string(),
				host_ip: ip.to_string(),
				host_port: Some(hp),
				host_range,
			})
			.collect())
	} else {
		let cp = parse_port_num(after)
			.map_err(|_| ComposeError::InvalidPort(format!("bad port: {}", shown(full))))?;
		Ok(vec![ParsedPort {
			container_port: cp,
			protocol: proto.to_string(),
			host_ip: ip.to_string(),
			host_port: None,
			host_range: None,
		}])
	}
}

/// Split at the LAST colon (to avoid splitting IPv6 addresses incorrectly).
fn split_last_colon(s: &str) -> (&str, &str) {
	if let Some(idx) = s.rfind(':') {
		(&s[..idx], &s[idx + 1..])
	} else {
		("", s)
	}
}

/// When `host_ports` contains exactly one port and `container_count > 1`, expand
/// the host side to a range starting at `host_ports[0]` (docker-compose semantics
/// for `8080:80-82` → 8080→80, 8081→81, 8082→82).
fn expand_single_host_port(
	host_ports: Vec<u16>,
	container_count: usize,
	spec: &str,
) -> Result<Vec<u16>> {
	if host_ports.len() == 1 && container_count > 1 {
		let start = host_ports[0];
		let end = start
			.checked_add((container_count - 1) as u16)
			.ok_or_else(|| {
				ComposeError::InvalidPort(format!("host port range overflow: {}", shown(spec)))
			})?;
		Ok((start..=end).collect())
	} else {
		Ok(host_ports)
	}
}

/// The first and last port of a host range that publishes one container port,
/// which is the form whose host port is chosen when the container is created.
/// `None` for a single host port and for a host range paired with a container
/// range.
fn published_range(host_ports: &[u16], container_count: usize) -> Option<(u16, u16)> {
	match host_ports {
		[first, .., last] if container_count == 1 => Some((*first, *last)),
		_ => None,
	}
}

pub(crate) const MAX_PORT_RANGE: usize = 1024;

/// The set of transport protocols podman accepts for a published port. A value
/// outside this set is rejected at config time rather than passed verbatim to
/// podman, which would only surface as an opaque create-time error.
const VALID_PROTOCOLS: [&str; 3] = ["tcp", "udp", "sctp"];

/// Validate a port's protocol suffix against the `tcp`/`udp`/`sctp` allow-list.
fn validate_protocol(proto: &str, full: &str) -> Result<()> {
	if VALID_PROTOCOLS.contains(&proto) {
		Ok(())
	} else {
		Err(ComposeError::InvalidPort(format!(
			"unsupported protocol '{}' in '{}'; use tcp, udp, or sctp",
			shown(proto),
			shown(full)
		)))
	}
}

/// Range-check a numeric port and narrow it to `u16`. Surfaces an out-of-range
/// value (e.g. `99999`) as a clear config error so the short and long port forms
/// fail the same way instead of overflowing or leaking a serde enum message.
fn port_in_range(n: u32, label: &str) -> Result<u16> {
	u16::try_from(n).map_err(|_| {
		ComposeError::InvalidPort(format!("port out of range (1-65535): {}", shown(label)))
	})
}

/// Parse a single port number, range-checked against 1-65535.
fn parse_port_num(s: &str) -> Result<u16> {
	let n: u32 = s
		.parse()
		.map_err(|_| ComposeError::InvalidPort(format!("bad port: {}", shown(s))))?;
	port_in_range(n, s)
}

/// Expand `start-end` or a single port string.
fn expand_port_range(s: &str) -> Result<Vec<u16>> {
	let s = s.trim();
	if let Some(idx) = s.find('-') {
		let start = parse_port_num(&s[..idx])?;
		let end = parse_port_num(&s[idx + 1..])?;
		// A range bound of 0 is runtime-assigned, not a port: `0-0:8080` would
		// publish a random port. A single `0` (`0:80`) is left as it is.
		if start == 0 || end == 0 {
			return Err(ComposeError::InvalidPort(format!(
				"port range bound 0 is not valid in a range; leave the host port out to get a random one: {}",
				shown(s)
			)));
		}
		if start > end {
			return Err(ComposeError::InvalidPort(format!(
				"start > end in range: {}",
				shown(s)
			)));
		}
		let count = (end as usize) - (start as usize) + 1;
		if count > MAX_PORT_RANGE {
			return Err(ComposeError::InvalidPort(format!(
				"port range too large ({count} ports, max {MAX_PORT_RANGE}): {}",
				shown(s)
			)));
		}
		Ok((start..=end).collect())
	} else {
		Ok(vec![parse_port_num(s)?])
	}
}

// ---------------------------------------------------------------------------
// Unit tests
// ---------------------------------------------------------------------------

#[cfg(test)]
#[path = "ports_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "ports_clip_tests.rs"]
mod clip_tests;
