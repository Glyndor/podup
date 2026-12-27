//! The host port a published range gives its container.
//!
//! A `ports:` entry that publishes one container port on a range of host ports
//! (`8000-9000:80`) names no single host port, and Podman takes one host port
//! per mapping. The create path therefore picks one free port of the range: the
//! port the container it replaces publishes, when that port is still free,
//! otherwise the lowest free port. The pick is announced on the operator's
//! output.
//!
//! A port is free when nothing binds it on the entry's address; an entry that
//! names no address needs it free on the wildcard and on the loopback address.
//! The ports of a
//! running container that is replaced count as free, because that container is
//! removed before the new one starts. A stopped container holds no port, so its
//! ports are probed like any other.
//!
//! A pick is claimed in the engine until its container has been started or its
//! create has failed, so two containers created in one run never get the same
//! port, even before either one has bound it. A container that is created and
//! never started binds nothing, so its claims stay until the invocation ends.
//! The claim covers the protocol and the port on every address. Another podup
//! process is not coordinated with.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Mutex;

use crate::engine::Engine;
use crate::error::{ComposeError, Result};
use crate::libpod::types::container::{ContainerInspect, HostBinding};
use crate::libpod::urlencoded;
use crate::libpod::API_PREFIX;
use crate::ports::ParsedPort;

/// The host ports the creates of one invocation have taken, each with the name
/// of the container that took it.
pub(in crate::backends::engine::workload::container) type HostPortClaims =
	Mutex<HashMap<(String, u16), String>>;

/// One host port the container being replaced publishes.
pub(in crate::backends::engine::workload::container) struct Binding {
	host_port: u16,
	container_port: u16,
	protocol: String,
	/// The address the container published the port on; empty for every interface.
	host_ip: String,
	/// Whether that container runs. A running one is removed before its
	/// replacement starts, so its ports are free by then.
	running: bool,
}

impl Engine {
	/// The host ports of the container `name`, read before a create replaces it.
	/// A container that does not exist publishes none.
	pub(in crate::backends::engine::workload::container) async fn host_bindings(
		&self,
		name: &str,
	) -> Result<Vec<Binding>> {
		let path = format!("{API_PREFIX}/containers/{}/json", urlencoded(name));
		match self.client.get_json::<ContainerInspect>(&path).await {
			Ok(inspect) => {
				let running = inspect
					.state
					.as_ref()
					.is_some_and(|state| state.status.as_deref() == Some("running"));
				Ok(inspect
					.network_settings
					.map(|settings| bindings_of(&settings.ports, running))
					.unwrap_or_default())
			}
			Err(e) if e.is_status(404) => Ok(Vec::new()),
			Err(e) => Err(ComposeError::Podman(e)),
		}
	}
}

/// The host bindings of an inspect answer, keyed the way Podman keys them
/// (`"80/tcp"`). A binding whose ports do not read as numbers is left out.
fn bindings_of(ports: &HashMap<String, Option<Vec<HostBinding>>>, running: bool) -> Vec<Binding> {
	let mut bindings = Vec::new();
	for (spec, hosts) in ports {
		let (container, protocol) = spec.split_once('/').unwrap_or((spec.as_str(), "tcp"));
		let Ok(container_port) = container.parse::<u16>() else {
			continue;
		};
		for host in hosts.iter().flatten() {
			let Some(host_port) = host
				.host_port
				.as_deref()
				.and_then(|p| p.parse::<u16>().ok())
			else {
				continue;
			};
			bindings.push(Binding {
				host_port,
				container_port,
				protocol: protocol.to_string(),
				host_ip: host.host_ip.clone().unwrap_or_default(),
				running,
			});
		}
	}
	bindings
}

/// Give every range entry of `ports` one host port of its range. An entry that
/// names no range passes through unchanged. `previous` holds the ports the
/// container being replaced publishes; `claims` holds the ports the creates of
/// this invocation have taken, and the ports picked here are added to it.
/// `named` holds the host ports that the services of the project name, so that
/// a range never takes one of them, whatever order the services are created in.
pub(in crate::backends::engine::workload::container) async fn choose_range_ports(
	claims: &HostPortClaims,
	container_name: &str,
	ports: Vec<ParsedPort>,
	previous: &[Binding],
	named: &HashSet<(String, u16)>,
) -> Result<Vec<ParsedPort>> {
	// The host ports that single entries name: no range may be given one of them.
	// It grows with each host port a range is given, so two entries of this
	// container never publish the same host port, whatever their container port.
	let mut explicit: HashSet<(String, u16)> = ports
		.iter()
		.filter(|p| p.host_range.is_none())
		.filter_map(|p| p.host_port.map(|port| (p.protocol.clone(), port)))
		.collect();
	let mut done: HashSet<(u16, u16, u16, String, String)> = HashSet::new();
	let mut out = Vec::with_capacity(ports.len());
	for port in ports {
		let Some((first, last)) = port.host_range else {
			// A port that is named, not ranged, is claimed like any other: the
			// range of another service of this run must not take it. The claim
			// is kept until this container is started or its create fails. The
			// result is discarded on purpose: two services may name one host port
			// on different addresses (127.0.0.1:8000 and 192.0.2.1:8000), which is
			// not an error here, and the engine decides whether the start can bind it.
			if let Some(host_port) = port.host_port {
				let _ = claim(claims, &(port.protocol.clone(), host_port), container_name);
			}
			out.push(port);
			continue;
		};
		// The expansion of one range yields an entry per host port. The first
		// of them stands for the whole range, the others are dropped.
		let group = (
			first,
			last,
			port.container_port,
			port.protocol.clone(),
			port.host_ip.clone(),
		);
		if !done.insert(group) {
			continue;
		}
		let host_port = pick(
			claims,
			container_name,
			&port,
			(first, last),
			previous,
			&explicit,
			named,
		)
		.await?;
		explicit.insert((port.protocol.clone(), host_port));
		tracing::warn!(
			"{container_name}: publishes host port {host_port} of the range {first}-{last} for container port {}/{}",
			port.container_port,
			port.protocol
		);
		out.push(ParsedPort {
			host_port: Some(host_port),
			host_range: None,
			..port
		});
	}
	Ok(out)
}

/// The host port one range entry gets: the port the replaced container
/// publishes in the range when it is still free, otherwise the lowest free
/// port of the range. A candidate is claimed before it is probed, so that no
/// other create of this invocation takes it while the probe runs. A candidate
/// this user may not bind is skipped like a busy one, and the error names the
/// refused ports when no candidate is left.
async fn pick(
	claims: &HostPortClaims,
	container_name: &str,
	port: &ParsedPort,
	(first, last): (u16, u16),
	previous: &[Binding],
	explicit: &HashSet<(String, u16)>,
	named: &HashSet<(String, u16)>,
) -> Result<u16> {
	let addresses = probe_addresses(&port.host_ip, ipv6_available().await)?;
	let kept = previous.iter().find(|b| {
		b.container_port == port.container_port
			&& b.protocol == port.protocol
			&& same_address(&b.host_ip, &port.host_ip)
			&& (first..=last).contains(&b.host_port)
	});
	let mut refused = Vec::new();
	for candidate in kept.map(|b| b.host_port).into_iter().chain(first..=last) {
		let key = (port.protocol.clone(), candidate);
		if explicit.contains(&key) || named.contains(&key) || !claim(claims, &key, container_name) {
			continue;
		}
		let own = previous.iter().any(|b| {
			b.running
				&& b.host_port == candidate
				&& b.protocol == port.protocol
				&& same_address(&b.host_ip, &port.host_ip)
		});
		if own {
			return Ok(candidate);
		}
		match probe_all(&addresses, candidate, &port.protocol).await? {
			Probe::Free => return Ok(candidate),
			Probe::Busy => {}
			Probe::Refused => refused.push(candidate),
		}
		release_claim(claims, &key);
	}
	if refused.is_empty() {
		return Err(ComposeError::InvalidPort(format!(
			"no free host port in {first}-{last} for container port {}/{}",
			port.container_port, port.protocol
		)));
	}
	let ports: Vec<String> = refused.iter().map(u16::to_string).collect();
	Err(ComposeError::InvalidPort(format!(
		"no free host port in {first}-{last} for container port {}/{}: permission denied binding {}",
		port.container_port,
		port.protocol,
		ports.join(", ")
	)))
}

/// Record `key` as taken by `owner`, unless another create holds it already. A
/// port the same owner holds is still its own. Returns whether the claim stands.
fn claim(claims: &HostPortClaims, key: &(String, u16), owner: &str) -> bool {
	let mut held = claims
		.lock()
		.unwrap_or_else(std::sync::PoisonError::into_inner);
	match held.entry(key.clone()) {
		Entry::Occupied(slot) => slot.get().as_str() == owner,
		Entry::Vacant(slot) => {
			slot.insert(owner.to_string());
			true
		}
	}
}

/// Give back the claim on `key`, when the probe found the port taken.
fn release_claim(claims: &HostPortClaims, key: &(String, u16)) {
	claims
		.lock()
		.unwrap_or_else(std::sync::PoisonError::into_inner)
		.remove(key);
}

/// Give back every port claimed for `owner`. Called once the container has been
/// started, whatever the answer, or when its create failed: only then is its
/// port bound or free again. A container that was created and never started
/// keeps its claim until the invocation ends.
pub(in crate::backends::engine::workload::container) fn release_claims(
	claims: &HostPortClaims,
	owner: &str,
) {
	claims
		.lock()
		.unwrap_or_else(std::sync::PoisonError::into_inner)
		.retain(|_, held| held.as_str() != owner);
}

/// The address a range is checked on: the entry's host IP, or the IPv4
/// wildcard when the entry names none.
fn host_address(host_ip: &str) -> Result<IpAddr> {
	if host_ip.is_empty() {
		return Ok(IpAddr::V4(Ipv4Addr::UNSPECIFIED));
	}
	host_ip.parse().map_err(|_| {
		ComposeError::InvalidPort(format!("host address '{host_ip}' is not an IP address"))
	})
}

/// The addresses a candidate port is probed on for an entry. An entry that names
/// no host address, or the IPv4 wildcard, is probed on the wildcard and on the
/// loopback address of each IP version: Windows and macOS let the wildcard bind
/// while a loopback socket holds the same port, and a port held on `::1` alone is
/// taken too. The IPv6 addresses are probed only when `ipv6` is set. An entry
/// that names an address is probed on that address only.
fn probe_addresses(host_ip: &str, ipv6: bool) -> Result<Vec<IpAddr>> {
	if normalize_address(host_ip) != "0.0.0.0" {
		return Ok(vec![host_address(host_ip)?]);
	}
	let mut addresses = vec![
		IpAddr::V4(Ipv4Addr::UNSPECIFIED),
		IpAddr::V4(Ipv4Addr::LOCALHOST),
	];
	if ipv6 {
		addresses.push(IpAddr::V6(Ipv6Addr::UNSPECIFIED));
		addresses.push(IpAddr::V6(Ipv6Addr::LOCALHOST));
	}
	Ok(addresses)
}

/// Whether this machine has IPv6: a socket can be bound on both the IPv6 wildcard
/// and the IPv6 loopback address. A machine without it is probed on IPv4 only.
async fn ipv6_available() -> bool {
	for address in [Ipv6Addr::UNSPECIFIED, Ipv6Addr::LOCALHOST] {
		let bound = tokio::net::TcpListener::bind(SocketAddr::new(IpAddr::V6(address), 0)).await;
		if bound.is_err() {
			return false;
		}
	}
	true
}

/// Probe `port` of `protocol` on every one of `addresses`. A port taken on any of
/// them is taken; a refusal on one is kept when none of them finds the port taken.
/// An IPv6 address whose socket cannot be opened is not probed: a host without
/// IPv6 does not hold the port.
async fn probe_all(addresses: &[IpAddr], port: u16, protocol: &str) -> Result<Probe> {
	let mut verdict = Probe::Free;
	for address in addresses {
		let probed = match probe_port(*address, port, protocol).await {
			Err(_) if address.is_ipv6() => continue,
			other => other?,
		};
		match probed {
			Probe::Busy => return Ok(Probe::Busy),
			Probe::Refused => verdict = Probe::Refused,
			Probe::Free => {}
		}
	}
	Ok(verdict)
}

/// Whether two host addresses, as the daemon or a `ports:` entry spells them,
/// name the same interface.
fn same_address(a: &str, b: &str) -> bool {
	normalize_address(a) == normalize_address(b)
}

/// The spelling of "every interface" made one: an empty address, `0.0.0.0` and
/// `::` all bind the wildcard.
fn normalize_address(address: &str) -> &str {
	match address {
		"" | "0.0.0.0" | "::" => "0.0.0.0",
		other => other,
	}
}

/// What a probe of one host port found.
enum Probe {
	/// The port can be bound.
	Free,
	/// Another socket holds the port.
	Busy,
	/// This user may not bind the port, as a privileged port without privileges.
	Refused,
}

/// Probe whether `port` of `protocol` can be bound on `address` right now. The
/// socket is closed again at once. A port that is already bound is busy, and a
/// port this user may not bind is refused; any other bind error is returned with
/// its text, so an address problem reaches the operator as itself. An SCTP
/// socket cannot be opened here, so an SCTP port is taken as free.
async fn probe_port(address: IpAddr, port: u16, protocol: &str) -> Result<Probe> {
	let addr = SocketAddr::new(address, port);
	let bound = match protocol {
		"tcp" => tokio::net::TcpListener::bind(addr).await.map(|_| ()),
		"udp" => tokio::net::UdpSocket::bind(addr).await.map(|_| ()),
		_ => return Ok(Probe::Free),
	};
	match bound {
		Ok(()) => Ok(Probe::Free),
		Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => Ok(Probe::Busy),
		Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => Ok(Probe::Refused),
		Err(e) => Err(ComposeError::InvalidPort(format!(
			"cannot bind {addr}: {e}"
		))),
	}
}

#[cfg(test)]
#[path = "published_ports_tests.rs"]
pub(in crate::backends::engine::workload::container) mod tests;

#[cfg(test)]
#[path = "published_ports_claims_tests.rs"]
mod claims_tests;

#[cfg(test)]
#[path = "published_ports_range_tests.rs"]
mod range_tests;

#[cfg(test)]
#[path = "published_ports_inspect_tests.rs"]
mod inspect_tests;

#[cfg(test)]
#[path = "published_ports_probe_tests.rs"]
mod probe_tests;
