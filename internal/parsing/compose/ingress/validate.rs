//! The checks a service's `x-podup-ingress:` declaration has to pass.
//!
//! What podup refuses is a declaration it cannot act on: a mode the filter
//! does not run in, a port it cannot publish, a name it needs for itself, and
//! a second service asking for an address that is already published.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use crate::compose::types::{
	ComposeFile, PackChoice, Service, ServiceNetworkConfig, ServiceNetworks,
};
use crate::error::{ComposeError, Result};

use super::is_generated_filter;

/// Check every container of the file that declares `x-podup-ingress:`.
///
/// The containers are read in file order: the services first, each with the
/// init steps it declares, then the jobs and their steps. A service that
/// publishes on an address another service already publishes on is refused
/// when the second one is read, and the first one is named.
pub(crate) fn validate(file: &ComposeFile) -> Result<()> {
	// The addresses published so far, each with the service that asked for it,
	// in file order.
	let mut published: Vec<(SocketAddr, String)> = Vec::new();
	for (name, service) in &file.services {
		// A null declaration is a declaration whatever the typed value is: an
		// override's null does not drop a base's declaration silently.
		if service.ingress_declared {
			return Err(null_declaration(name));
		}
		if service.ingress.is_some() {
			check_service(name, file, service, &mut published)?;
		}
		for (step_name, step) in crate::compose::pre_start::declared_steps(name, service) {
			if step.ingress.is_some() || step.ingress_declared {
				return Err(step_refused("service", &step_name));
			}
		}
	}
	check_ports_of_others(file, &published)?;
	for (name, job) in &file.jobs {
		if job.service.ingress.is_some() || job.service.ingress_declared {
			return Err(job_refused(name));
		}
		for (step_name, step) in crate::compose::pre_start::declared_steps(name, &job.service) {
			if step.ingress.is_some() || step.ingress_declared {
				return Err(step_refused("job", &step_name));
			}
		}
	}
	Ok(())
}

/// A null value under `x-podup-ingress:`: it declares nothing, and it is
/// refused rather than read as the absence of the key.
pub(crate) fn null_declaration(name: &str) -> ComposeError {
	ComposeError::Invalid(format!(
		"service '{}' x-podup-ingress: a null value declares nothing; remove the key or write the declaration",
		crate::error::sanitize_name(name)
	))
}

/// The checks one declaring service has to pass, in the order they are read.
fn check_service(
	name: &str,
	file: &ComposeFile,
	service: &Service,
	published: &mut Vec<(SocketAddr, String)>,
) -> Result<()> {
	let Some(spec) = &service.ingress else {
		return Ok(());
	};
	let who = crate::error::sanitize_name(name);
	let at = format!("service '{who}' x-podup-ingress");
	match file.podman_pod() {
		Err(reason) => return Err(ComposeError::Invalid(reason)),
		Ok(true) => {
			return Err(refused(
				&at,
				"pod mode is not supported; remove one of them",
			))
		}
		Ok(false) => {}
	}
	if service.network_mode.is_some() {
		return Err(refused(
			&at,
			"network_mode shares or replaces the service network; remove it",
		));
	}
	if !service.ports.is_empty() {
		return Err(refused(
			&at,
			"the service also declares ports; move the published port to publish and remove ports",
		));
	}
	// The filter takes the owner's place on its own networks, and the entry of
	// `default` is replaced by them. An option of that entry would be lost, so
	// it is refused here, and named.
	if let ServiceNetworks::Map(map) = &service.networks {
		if map.len() == 1 {
			if let Some(Some(config)) = map.get("default") {
				if let Some(option) = carried_option(config) {
					return Err(refused(
						&at,
						&format!("the default network entry sets {option}, which the filter cannot keep; remove it, or declare the network without it"),
					));
				}
			}
		}
	}
	if spec.port == 0 {
		return Err(refused(&at, "port must be 1 to 65535"));
	}
	if spec.policy.trim().is_empty() {
		return Err(refused(&at, "policy must name a policy file"));
	}
	let publish = spec.publish.as_str();
	let address = match publish.parse::<SocketAddr>() {
		Ok(address) if address.port() != 0 => address,
		_ => {
			return Err(refused(
				&at,
				"publish must be IP:PORT with an explicit IP address",
			));
		}
	};
	// Compared as sockets, not as text: the same address can be written two
	// ways, and a wildcard binds what a specific address on the same port needs.
	if let Some((_, other)) = published
		.iter()
		.find(|(taken, _)| overlaps(*taken, address))
	{
		return Err(refused(
			&at,
			&format!(
				"publish {} is already used by service '{other}'",
				crate::error::sanitize_name(publish)
			),
		));
	}
	published.push((address, who.to_string()));
	if let Some(PackChoice::Word(word)) = &spec.pack {
		if word != "none" {
			return Err(refused(&at, "pack must be none or {name, version, digest}"));
		}
	}
	if let Some(PackChoice::Named(pack)) = &spec.pack {
		if !is_digest_form(&pack.digest) {
			return Err(refused(
				&at,
				"pack digest must be sha256: followed by 64 lower-case hex digits",
			));
		}
	}
	// The limits are read by the parsers the engine uses for a service's own, so
	// the filter's limits are judged the same way; an empty value is unset.
	// A limit of 0 or less reads as no limit, and the filter must always have one.
	if let Some(text) = super::service::given_limit(spec.mem_limit.as_deref()) {
		if crate::size::parse_memory(text).is_none_or(|bytes| bytes <= 0) {
			return Err(refused(
				&at,
				&format!("mem_limit {text:?} is not a valid memory amount"),
			));
		}
	}
	// Below 0.01 CPU the engine's CFS quota (nanos / 10_000 per 100 ms period)
	// falls under the 1000 us minimum podman accepts, so the floor is 0.01.
	if let Some(text) = super::service::given_limit(spec.cpus.as_deref()) {
		if crate::size::parse_cpus(text).is_none_or(|nanos| nanos < 10_000_000) {
			return Err(refused(
				&at,
				&format!("cpus {text:?} is not a valid CPU count"),
			));
		}
	}
	Ok(())
}

/// Refuse a container that publishes a host port a filter already publishes on:
/// a service, a job or an init step, declaring the filter or not. The `ports:`
/// entries are read with the parser the engine uses. An entry with no host IP
/// binds every address, so it is taken as both families' wildcard. The filter
/// publishes TCP, so a UDP entry is not compared; an entry with no host port
/// or a host IP that is not an address cannot be compared and is left alone.
fn check_ports_of_others(file: &ComposeFile, published: &[(SocketAddr, String)]) -> Result<()> {
	// A generated filter publishes the address its owner declares, so it is not
	// compared here. That is safe because `add_ingress` runs on the same file
	// next and refuses a marked service that differs in anything from the
	// filter it would generate, the port included.
	let services = file
		.services
		.iter()
		.filter(|(name, service)| !is_generated_filter(file, name, service))
		.map(|(name, service)| ("service", name, service));
	let jobs = file
		.jobs
		.iter()
		.map(|(name, job)| ("job", name, &job.service));
	for (kind, name, service) in services.chain(jobs) {
		let owner = format!("{kind} '{}'", crate::error::sanitize_name(name));
		check_container_ports(&owner, &service.ports, published)?;
		for (step_name, step) in crate::compose::pre_start::declared_steps(name, service) {
			let who = format!("{kind} '{}'", crate::error::sanitize_name(&step_name));
			check_container_ports(&who, &step.ports, published)?;
		}
	}
	Ok(())
}

/// The ports of one container against the published addresses.
fn check_container_ports(
	who: &str,
	ports: &[crate::compose::types::PortMapping],
	published: &[(SocketAddr, String)],
) -> Result<()> {
	if ports.is_empty() {
		return Ok(());
	}
	for port in crate::ports::parse_ports(ports)? {
		let Some(host_port) = port.host_port.filter(|port| *port != 0) else {
			continue;
		};
		if port.protocol != "tcp" {
			continue;
		}
		// An IPv6 zone names the interface of a link-local address; the zone of
		// the unspecified address is ignored by the kernel, so it is dropped here.
		let host_ip = port
			.host_ip
			.trim_start_matches('[')
			.trim_end_matches(']')
			.split('%')
			.next()
			.unwrap_or_default();
		let ips: Vec<IpAddr> = if host_ip.is_empty() {
			vec![Ipv4Addr::UNSPECIFIED.into(), Ipv6Addr::UNSPECIFIED.into()]
		} else {
			match host_ip.parse::<IpAddr>() {
				Ok(ip) => vec![ip],
				Err(_) => continue,
			}
		};
		for ip in ips {
			let address = SocketAddr::new(ip, host_port);
			if let Some((taken, other)) = published
				.iter()
				.find(|(taken, _)| overlaps(*taken, address))
			{
				return Err(ComposeError::Invalid(format!(
					"{who} ports: host port {host_port} is already used by service '{}' x-podup-ingress: publish {taken}",
					crate::error::sanitize_name(other)
				)));
			}
		}
	}
	Ok(())
}

/// Whether `text` has the form of a pack digest: `sha256:` and 64 lower-case hex
/// digits. Only the form is checked here; the digest is compared with the pack
/// by the change that reads the pack.
fn is_digest_form(text: &str) -> bool {
	text.strip_prefix("sha256:").is_some_and(|hex| {
		hex.len() == 64
			&& hex
				.bytes()
				.all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
	})
}

/// Whether two published addresses can both be bound. The same address clashes,
/// and so does a wildcard against an address of its family on the same port. An
/// IPv6 wildcard is dual-stack, so it also clashes with an IPv4 address on that
/// port; an IPv4 wildcard does not reach an IPv6 address.
fn overlaps(a: SocketAddr, b: SocketAddr) -> bool {
	if a.port() != b.port() {
		return false;
	}
	// The kernel binds an IPv4-mapped address as the IPv4 address it stands for,
	// so both sides are compared in their canonical form: `::ffff:127.0.0.1` is
	// `127.0.0.1`, and `::ffff:0.0.0.0` is the IPv4 wildcard.
	match (a.ip().to_canonical(), b.ip().to_canonical()) {
		(IpAddr::V4(x), IpAddr::V4(y)) => x == y || x.is_unspecified() || y.is_unspecified(),
		(IpAddr::V6(x), IpAddr::V6(y)) => x == y || x.is_unspecified() || y.is_unspecified(),
		(IpAddr::V6(v6), IpAddr::V4(_)) | (IpAddr::V4(_), IpAddr::V6(v6)) => v6.is_unspecified(),
	}
}

/// A refusal about one declaration, named after the service that carries it.
/// The first option of a `default` network entry that the filter's layout
/// does not keep, by its key in the file.
fn carried_option(config: &ServiceNetworkConfig) -> Option<&'static str> {
	[
		(
			config
				.aliases
				.as_ref()
				.is_some_and(|names| !names.is_empty()),
			"aliases",
		),
		(config.ipv4_address.is_some(), "ipv4_address"),
		(config.ipv6_address.is_some(), "ipv6_address"),
		(!config.link_local_ips.is_empty(), "link_local_ips"),
		(config.priority.is_some(), "priority"),
		(config.mac_address.is_some(), "mac_address"),
		(!config.driver_opts.is_empty(), "driver_opts"),
		(config.gw_priority.is_some(), "gw_priority"),
		(config.interface_name.is_some(), "interface_name"),
	]
	.into_iter()
	.find(|(set, _)| *set)
	.map(|(_, name)| name)
}

fn refused(at: &str, reason: &str) -> ComposeError {
	ComposeError::Invalid(format!("{at}: {reason}"))
}

/// A job is not a service, and the filter stands in front of services.
fn job_refused(name: &str) -> ComposeError {
	ComposeError::Invalid(format!(
		"job '{}' x-podup-ingress: is supported on services only",
		crate::error::sanitize_name(name)
	))
}

/// An init step is not a service either, and the filter stands in front of
/// services.
fn step_refused(kind: &str, name: &str) -> ComposeError {
	ComposeError::Invalid(format!(
		"{kind} '{}' x-podup-ingress: is supported on services only",
		crate::error::sanitize_name(name)
	))
}

#[cfg(test)]
#[path = "validate/tests.rs"]
mod tests;

#[cfg(test)]
#[path = "validate/load_tests.rs"]
mod load_tests;

#[cfg(test)]
#[path = "validate/load_shape_tests.rs"]
mod load_shape_tests;

#[cfg(test)]
#[path = "validate/case_rows_tests.rs"]
mod case_rows_tests;

#[cfg(test)]
#[path = "validate/policy_path_tests.rs"]
mod policy_path_tests;

#[cfg(test)]
#[path = "validate/port_tests.rs"]
mod port_tests;
