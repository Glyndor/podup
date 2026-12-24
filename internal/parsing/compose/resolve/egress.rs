//! Validation of a service's `x-podup-egress:` declaration.
//!
//! The host and port rules are the proxy crate's own (`podup_egress::rules`),
//! so a host the proxy would refuse is refused here too, when the compose file
//! is validated.

use podup_egress::rules::{normalise_host, parse_port, Host, HostError};

use crate::compose::types::service::EgressRule;
use crate::compose::types::{ComposeFile, Service};
use crate::error::{ComposeError, Result};

/// Check the `x-podup-egress:` list of one container (a service or an init
/// step) and the networks that go with it. `name` labels the container in the
/// messages; `owner` is the service that owns it, and the reserved names of the
/// egress proxy derive from it, never from an init step's label. The proxy
/// service and networks are reserved unless that service carries the marker
/// written by `podup config`, which `add_proxies` replaces on reload. A service
/// without the key passes.
/// A job never runs with the egress proxy: a job that declares the list is refused,
/// naming the job.
pub(crate) fn refuse_job_egress(job: &str, service: &Service) -> Result<()> {
	if service.egress.is_none() {
		return Ok(());
	}
	Err(ComposeError::Unsupported(format!(
		"job '{}' declares x-podup-egress; this version enforces x-podup-egress on services only",
		crate::error::sanitize_name(job)
	)))
}

pub(super) fn validate_egress(
	name: &str,
	owner: &str,
	file: &ComposeFile,
	service: &Service,
) -> Result<()> {
	let Some(rules) = &service.egress else {
		return Ok(());
	};
	let who = crate::error::sanitize_name(name);
	match file.podman_pod() {
		Err(reason) => return Err(ComposeError::Invalid(reason)),
		Ok(true) => {
			return Err(ComposeError::Unsupported(format!(
				"service '{who}' declares x-podup-egress and x-podman-pod: true; egress is \
				 not supported in pod mode, so remove one of them"
			)));
		}
		Ok(false) => {}
	}
	if service.network_mode.is_some() {
		return Err(ComposeError::Unsupported(format!(
			"service '{who}' declares x-podup-egress and network_mode; the egress list \
			 needs its own networks, so remove network_mode"
		)));
	}
	let networks = service.networks.names();
	if networks.is_empty() {
		return Err(ComposeError::Unsupported(format!(
			"service '{who}' declares x-podup-egress but joins no network; with no networks: \
			 it is on the default network, which is not declared 'internal: true'"
		)));
	}
	// Only a network declared `internal: true` and not `external`: podup cannot vouch
	// for an external network, and a network with no `internal:` key is routed.
	for net in &networks {
		let definition = file.networks.get(net).and_then(|cfg| cfg.as_ref());
		let internal = net != "default"
			&& definition.and_then(|cfg| cfg.internal) == Some(true)
			&& definition.and_then(|cfg| cfg.external) != Some(true);
		if !internal {
			let why = if net == "default" {
				"is the default network, which routes out"
			} else if definition.and_then(|cfg| cfg.external) == Some(true) {
				"is external, which podup cannot vouch for; declare it without `external:`"
			} else {
				"is not declared 'internal: true'"
			};
			return Err(ComposeError::Unsupported(format!(
				"service '{who}' declares x-podup-egress but its network '{}' {why}; \
				 set `internal: true` on that network, or remove the declaration",
				crate::error::sanitize_name(net)
			)));
		}
	}
	let twin = format!("{owner}-egress");
	let marked_proxy = file.services.get(&twin).is_some_and(|proxy| {
		proxy.unknown.get(super::super::egress::MARK)
			== Some(&serde_yaml::Value::String(owner.to_string()))
	});
	for reserved in [format!("egress-in-{owner}"), format!("egress-out-{owner}")] {
		if file.networks.contains_key(&reserved) && !marked_proxy {
			return Err(ComposeError::Unsupported(format!(
				"service '{who}' declares x-podup-egress, and the network name '{}' is reserved \
				 for the egress proxy; rename the network",
				crate::error::sanitize_name(&reserved)
			)));
		}
	}
	if (file.services.contains_key(&twin) && !marked_proxy) || file.jobs.contains_key(&twin) {
		return Err(ComposeError::Unsupported(format!(
			"service '{who}' declares x-podup-egress, and the service name '{}' is reserved \
			 for its egress proxy; rename the service",
			crate::error::sanitize_name(&twin)
		)));
	}
	for (index, rule) in rules.iter().enumerate() {
		check_entry(name, index, rule)?;
	}
	Ok(())
}

/// One entry: exactly one of `host` (with optional `ports`) or `tcp`.
fn check_entry(service: &str, index: usize, rule: &EgressRule) -> Result<()> {
	let at = format!(
		"service '{}' x-podup-egress[{index}]",
		crate::error::sanitize_name(service)
	);
	match (&rule.host, &rule.tcp) {
		(Some(host), None) => {
			if rule.ports.contains(&0) {
				return Err(invalid(&at, "ports has 0; a port must be 1 to 65535"));
			}
			check_host_field(&at, host)
		}
		(None, Some(tcp)) => {
			if !rule.ports.is_empty() {
				return Err(invalid(
					&at,
					&format!("ports is only allowed with host, not with tcp {tcp:?}"),
				));
			}
			check_tcp(&at, tcp)
		}
		(Some(_), Some(_)) => Err(invalid(&at, "set either host or tcp, not both")),
		(None, None) => Err(invalid(&at, "set one of host or tcp")),
	}
}

/// The `host:` field: a name or an address, or a name under a leading `*.`.
fn check_host_field(at: &str, raw: &str) -> Result<()> {
	let (body, wildcard) = match raw.strip_prefix("*.") {
		Some(rest) => (rest, true),
		None => (raw, false),
	};
	let host = normalise_host(body).map_err(|reason| invalid_host(at, raw, host_reason(reason)))?;
	if wildcard && !matches!(host, Host::Name(_)) {
		return Err(invalid_host(
			at,
			raw,
			"a wildcard needs a host name after *.",
		));
	}
	Ok(())
}

/// The `tcp:` field: one `host:port`. It names one destination, so a wildcard
/// is refused, as the proxy's forward lines refuse it.
fn check_tcp(at: &str, raw: &str) -> Result<()> {
	if raw.starts_with('*') {
		return Err(invalid_host(at, raw, "tcp takes one host, not a wildcard"));
	}
	let (host, port) =
		split_tcp(raw).ok_or_else(|| invalid(at, &format!("tcp {raw:?} must be host:port")))?;
	normalise_host(host).map_err(|reason| invalid_host(at, raw, host_reason(reason)))?;
	if parse_port(port).is_none() {
		return Err(invalid(
			at,
			&format!("tcp {raw:?} has port {port:?}; a port must be 1 to 65535"),
		));
	}
	Ok(())
}

/// Split `host:port`. A bare IPv6 address has colons of its own, so it must be
/// bracketed, as `[::1]:443`; the host keeps its brackets for `normalise_host`.
/// The generated proxy reads a `tcp:` entry the same way, so both use this.
pub(crate) fn split_tcp(raw: &str) -> Option<(&str, &str)> {
	if raw.starts_with('[') {
		let close = raw.find(']')?;
		let port = raw[close + 1..].strip_prefix(':')?;
		return Some((&raw[..=close], port));
	}
	let (host, port) = raw.rsplit_once(':')?;
	if host.contains(':') {
		return None;
	}
	Some((host, port))
}

/// The reason text the compose validation reports for each refused host.
fn host_reason(error: HostError) -> &'static str {
	match error {
		HostError::Empty => "the host is empty",
		HostError::TooLong => "the host is longer than 253 bytes",
		HostError::BadLabel => "the host is not a valid name or address",
		HostError::NumericLabel => {
			"the last label is numeric, which some resolvers read as an address"
		}
		HostError::BadAddress => "the address does not parse as IPv6",
	}
}

fn invalid(at: &str, reason: &str) -> ComposeError {
	ComposeError::Invalid(format!("{at}: {reason}"))
}

fn invalid_host(at: &str, raw: &str, reason: &str) -> ComposeError {
	invalid(
		at,
		&format!(
			"host {} is not accepted: {reason}",
			crate::error::sanitize_name(raw)
		),
	)
}
