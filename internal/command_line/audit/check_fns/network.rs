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

/// The key the generated egress proxy carries, as `compose::egress` writes it.
/// The binary cannot name the library's constant, so the text is copied here.
/// A proxy's way out belongs to the service that declares it, so the proxy is
/// not reported.
const PROXY_MARK: &str = "x-podup-egress-proxy";

/// The key the generated ingress filter carries, as `compose::ingress` writes
/// it. The binary cannot name the library's constant, so the text is copied
/// here. A filter's way in belongs to the service that declares it, so the
/// filter is not reported.
const FILTER_MARK: &str = "x-podup-ingress-proxy";

/// How many shared-namespace links are followed before the chain is reported
/// as unknown. A longer chain, or a loop, is not followed.
const MAX_CHAIN: usize = 8;

/// One way a service's traffic can leave the project, as far as the file shows.
enum Route {
	/// A route the file shows: a non-internal network, the host namespace, or
	/// the default bridge.
	Direct(String),
	/// A route the file does not settle offline: an external network, or a
	/// shared namespace whose owner is not in this file.
	Unknown(String),
}

impl Route {
	/// The same route, with the reason said through another container.
	fn through(self, owner: &str) -> Route {
		match self {
			Route::Direct(why) => {
				Route::Direct(format!("through the namespace of `{owner}`: {why}"))
			}
			Route::Unknown(why) => {
				Route::Unknown(format!("through the namespace of `{owner}`: {why}"))
			}
		}
	}
}

/// `undeclared_outbound`: a service that declares no `x-podup-egress` and has
/// a possible route out. A non-internal network, the host namespace or the
/// default bridge is a direct route. An external network, or a shared
/// namespace this file cannot resolve, is reported as unknown, never as safe.
pub fn check_undeclared_outbound(
	service_name: &str,
	service: &Service,
	file: &ComposeFile,
) -> Vec<Finding> {
	if service.egress.is_some()
		|| is_generated_proxy(file, service_name, service)
		|| is_generated_filter(file, service_name, service)
	{
		return Vec::new();
	}
	routes(file, service, 0)
		.into_iter()
		.map(|route| {
			let reason = match route {
				Route::Direct(why) => format!(
					"{why}; it declares no x-podup-egress, so nothing says where it may connect"
				),
				Route::Unknown(why) => format!(
					"unknown: {why}; the file does not settle whether it reaches beyond the project, and it declares no x-podup-egress"
				),
			};
			finding(service_name, "undeclared_outbound", &reason)
		})
		.collect()
}

/// Whether a container is the generated proxy of a declaring service, as the
/// loader writes it: a top-level service named `<owner>-egress`, marked with the
/// owner's name, where the owner declares a list. A job or an init step that
/// carries the mark does not qualify; it is audited like any other container.
fn is_generated_proxy(file: &ComposeFile, name: &str, service: &Service) -> bool {
	let Some(owner) = service
		.unknown
		.get(PROXY_MARK)
		.and_then(|value| value.as_str())
	else {
		return false;
	};
	name == format!("{owner}-egress")
		&& file.services.contains_key(name)
		&& file
			.services
			.get(owner)
			.is_some_and(|declaring| declaring.egress.is_some())
}

/// Whether the container is the generated ingress filter of a declaring
/// service, as the loader writes it: a top-level service named
/// `<owner>-ingress`, marked with the owner's name, where the owner declares
/// the filter. A job or an init step that carries the mark does not qualify;
/// it is audited like any other container.
fn is_generated_filter(file: &ComposeFile, name: &str, service: &Service) -> bool {
	let Some(owner) = service
		.unknown
		.get(FILTER_MARK)
		.and_then(|value| value.as_str())
	else {
		return false;
	};
	name == format!("{owner}-ingress")
		&& file.services.contains_key(name)
		&& file
			.services
			.get(owner)
			.is_some_and(|declaring| declaring.ingress.is_some())
}

/// Every route the service has, one per non-internal or unresolved network,
/// or the single route its `network_mode` gives.
fn routes(file: &ComposeFile, service: &Service, depth: usize) -> Vec<Route> {
	match service.network_mode.as_deref() {
		Some("none") => Vec::new(),
		Some("host") => vec![Route::Direct("the host network namespace".to_string())],
		Some("bridge") => {
			vec![Route::Direct(
				"the default bridge network, which is not internal".to_string(),
			)]
		}
		Some(mode) if mode.starts_with("service:") || mode.starts_with("container:") => {
			shared_routes(file, mode, depth)
		}
		Some(mode) => vec![Route::Unknown(format!(
			"network_mode `{mode}` is not one this check reads"
		))],
		None => attached_networks(service)
			.iter()
			.filter_map(|name| network_route(file, name))
			.collect(),
	}
}

/// The route of one attached network, or none when it is internal.
fn network_route(file: &ComposeFile, name: &str) -> Option<Route> {
	if is_external(file, name) {
		return Some(Route::Unknown(format!(
			"external network `{name}`, whose definition is not in this file"
		)));
	}
	if let Some(identity) = definition(file, name).and_then(|config| config.name.as_deref()) {
		// Keys that name the same live network must agree on its isolation; when
		// they do not, the file does not say which one this attachment gets.
		let sharing: Vec<(&String, bool)> = file
			.networks
			.iter()
			.filter_map(|(key, config)| {
				let config = config.as_ref()?;
				(config.name.as_deref() == Some(identity))
					.then(|| (key, config.internal == Some(true)))
			})
			.collect();
		let internal_some = sharing.iter().any(|(_, internal)| *internal);
		let routed_some = sharing.iter().any(|(_, internal)| !*internal);
		if internal_some && routed_some {
			let keys: Vec<&str> = sharing.iter().map(|(key, _)| key.as_str()).collect();
			return Some(Route::Unknown(format!(
				"networks {keys:?} share the live name `{identity}` with different isolation settings"
			)));
		}
	}
	let internal = definition(file, name).is_some_and(|config| config.internal == Some(true));
	(!internal).then(|| Route::Direct(format!("network `{name}`, which is not internal")))
}

/// The routes of the container whose namespace this one shares. A name this
/// file does not hold is unknown, and so is a chain too long to follow.
fn shared_routes(file: &ComposeFile, mode: &str, depth: usize) -> Vec<Route> {
	let target = mode.split_once(':').map_or("", |(_, rest)| rest);
	if depth >= MAX_CHAIN {
		return vec![Route::Unknown(format!(
			"the shared namespace chain through `{target}` is longer than {MAX_CHAIN} links"
		))];
	}
	let Some(owner) = find_target(file, mode) else {
		return vec![Route::Unknown(format!(
			"shares the namespace of `{target}`, which this file does not name unambiguously"
		))];
	};
	routes(file, owner, depth + 1)
		.into_iter()
		.map(|route| route.through(target))
		.collect()
}

/// The container a namespace link names, as the runtime reads it. `service:`
/// names a service key only. `container:` names a literal container, which
/// this file can establish only through an explicit `container_name`; a
/// compose key that merely shares the text is not that container. No match,
/// or more than one, is not resolved.
fn find_target<'a>(file: &'a ComposeFile, mode: &str) -> Option<&'a Service> {
	if let Some(name) = mode.strip_prefix("service:") {
		return file.services.get(name);
	}
	let name = mode.strip_prefix("container:")?;
	let mut matches = file
		.services
		.values()
		.chain(file.jobs.values().map(|job| &job.service))
		.filter(|service| service.container_name.as_deref() == Some(name));
	let first = matches.next()?;
	matches.next().is_none().then_some(first)
}
