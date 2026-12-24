//! Network checks: a service on the default network, a service attached to a
//! network that is not internal, and a service attached to an external
//! network whose definition is not in the file. All three are opt-in, and
//! none of them applies to a service whose `network_mode` replaces the
//! compose networks (`none`, `host`, `container:*`, `service:*`).

use podup::compose::types::{ComposeFile, NetworkConfig, Service};

use super::{finding, Finding};

/// The name compose gives the project network a service joins when it names
/// no network.
const DEFAULT_NETWORK: &str = "default";

/// Whether the service joins compose networks at all. A `network_mode`
/// replaces them, so the network checks have nothing to read.
fn joins_compose_networks(service: &Service) -> bool {
	service.network_mode.is_none()
}

/// The networks a service is attached to. A service that names none joins
/// the default network, so that is what it is attached to.
fn attached_networks(service: &Service) -> Vec<String> {
	let names = service.networks.names();
	if names.is_empty() {
		vec![DEFAULT_NETWORK.to_string()]
	} else {
		names
	}
}

/// Whether the service lands on the default network: it names no network
/// (missing, `[]` or `{}`), or it names `default` explicitly.
fn joins_default(service: &Service) -> bool {
	attached_networks(service)
		.iter()
		.any(|name| name == DEFAULT_NETWORK)
}

/// The top-level definition of a network the service attaches, when the file
/// declares one with a body.
fn definition<'a>(file: &'a ComposeFile, name: &str) -> Option<&'a NetworkConfig> {
	file.networks.get(name)?.as_ref()
}

/// Whether a network is declared `external: true`, so its definition lives
/// outside this file and its settings cannot be read here.
fn is_external(file: &ComposeFile, name: &str) -> bool {
	definition(file, name).is_some_and(|config| config.external == Some(true))
}

/// One finding when the service lands on the default network.
pub fn check_default_network(
	service_name: &str,
	service: &Service,
	_file: &ComposeFile,
) -> Vec<Finding> {
	if !joins_compose_networks(service) || !joins_default(service) {
		return Vec::new();
	}
	vec![finding(
		service_name,
		"default_network",
		"attached to the default network; name a network of its own so the service reaches only the services it needs",
	)]
}

/// One finding per attached network that is not internal. A network with no
/// `internal` setting, or `internal: false`, or no body at all, is not
/// internal. An external network is left to `external_network_unknown`,
/// because its setting is not in this file.
pub fn check_network_not_internal(
	service_name: &str,
	service: &Service,
	file: &ComposeFile,
) -> Vec<Finding> {
	if let Some(mode) = service.network_mode.as_deref() {
		if mode == "none"
			|| mode == "host"
			|| mode.starts_with("service:")
			|| mode.starts_with("container:")
		{
			return Vec::new();
		}
		let mode = podup::ui::sanitize_cell(mode);
		return vec![finding(
			service_name,
			"network_not_internal",
			&format!(
				"network_mode `{mode}` gives the service a route the file does not mark as internal"
			),
		)];
	}
	if !joins_compose_networks(service) {
		return Vec::new();
	}
	let mut out = Vec::new();
	for name in attached_networks(service) {
		if is_external(file, &name) {
			continue;
		}
		let internal = definition(file, &name).is_some_and(|config| config.internal == Some(true));
		if !internal {
			out.push(finding(
				service_name,
				"network_not_internal",
				&format!(
					"attached to network `{name}`, which is not internal: it may give the service a route outside the project"
				),
			));
		}
	}
	out
}

/// One finding per attached network that is declared external: the file
/// names it, but its definition lives outside the file.
pub fn check_external_network_unknown(
	service_name: &str,
	service: &Service,
	file: &ComposeFile,
) -> Vec<Finding> {
	if !joins_compose_networks(service) {
		return Vec::new();
	}
	let mut out = Vec::new();
	for name in attached_networks(service) {
		if is_external(file, &name) {
			out.push(finding(
				service_name,
				"external_network_unknown",
				&format!(
					"attached to external network `{name}`, whose definition is not in this file, so its isolation cannot be read here"
				),
			));
		}
	}
	out
}
