//! The network options that a job or an init step sets, in pod mode. The pod
//! attaches each network once, from the services, so an address, a MAC address,
//! aliases, an interface name or driver options that a job or a step sets are
//! not applied to it. They are refused rather than dropped in silence.

use crate::compose::types::{Service, ServiceNetworkConfig};
use crate::error::{ComposeError, Result};

/// Refuse the first network of `container` that a job or an init step, named
/// `who` (`kind` is `job` or `init step`), sets a field of the pod does not apply.
pub(super) fn validate_pod_networks(who: &str, container: &Service, kind: &str) -> Result<()> {
	for net in container.networks.names() {
		let Some(config) = container.networks.config_for(&net) else {
			continue;
		};
		if let Some(field) = unapplied_field(config) {
			return Err(ComposeError::Invalid(format!(
				"{kind} '{}' sets networks.{}.{field}, which x-podman-pod does not apply: the \
				 pod attaches each network once, from the services; put it on the service, or \
				 leave x-podman-pod off",
				crate::error::sanitize_name(who),
				crate::error::sanitize_name(&net),
			)));
		}
	}
	Ok(())
}

/// The first field of `config` that the pod does not apply, when it is set.
fn unapplied_field(config: &ServiceNetworkConfig) -> Option<&'static str> {
	[
		(config.ipv4_address.is_some(), "ipv4_address"),
		(config.ipv6_address.is_some(), "ipv6_address"),
		(config.mac_address.is_some(), "mac_address"),
		(
			config.aliases.as_ref().is_some_and(|a| !a.is_empty()),
			"aliases",
		),
		(config.interface_name.is_some(), "interface_name"),
		(!config.driver_opts.is_empty(), "driver_opts"),
	]
	.into_iter()
	.find_map(|(set, field)| set.then_some(field))
}

#[cfg(test)]
#[path = "validate_pod_networks_tests.rs"]
mod tests;
