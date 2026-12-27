//! Engine glue for the `x-podman-pod` extension.
//!
//! Owns the pod's request/response wiring (create, inspect, remove), the
//! pre-flight validation the `up`/`create` paths run before any container
//! is created, and the config hash that decides whether an existing pod
//! must be recreated.

mod ensure;
mod foreign;
mod hash;
mod network_options;
mod validate;

#[cfg(test)]
#[path = "pod_hash_attachment.rs"]
mod pod_hash_attachment;
#[cfg(test)]
#[path = "shm_tests.rs"]
mod shm_tests;
#[cfg(test)]
#[path = "validate_attachment_tests.rs"]
mod validate_attachment_tests;
#[cfg(test)]
#[path = "validate_tests.rs"]
mod validate_tests;

#[cfg(all(test, unix))]
#[path = "engine_more_tests.rs"]
mod engine_more_tests;
#[cfg(all(test, unix))]
mod engine_tests;

pub(crate) use ensure::PodState;
pub(crate) use hash::pod_config_hash;
pub(crate) use network_options::{pod_network_options, PodNetworkOptions};
pub(crate) use validate::validate_pod_or_refuse;

// `Engine::ensure_pod` lives on the impl in `ensure.rs`; the free
// `validate_pod_or_refuse` is the pre-flight entry the `up`/`create` paths
// call. Re-exported here so callers see one `pod` module, not three.

use crate::libpod::types::pod::PodSpecGenerator;
use crate::ports::ParsedPort;

/// The label the engine stamps on every pod it owns, used by `down` and
/// `down --remove-orphans` to find the pod.
pub(in crate::backends::engine) const POD_PROJECT_LABEL: &str = "podup.project";

/// The label that records the hash of the pod's create-time surface. A change
/// in any value fixed when the pod is created means the pod has to be
/// recreated.
pub(in crate::backends::engine) const POD_HASH_LABEL: &str = "podup.pod-config-hash";

/// Build the `hostadd` list: one `<service>:127.0.0.1` entry per service, so
/// `db:5432` written in a compose file resolves to the shared namespace the
/// way it resolves on a compose project network.
pub(in crate::backends::engine) fn hostadd_for_services<I, S>(services: I) -> Vec<String>
where
	I: IntoIterator<Item = S>,
	S: AsRef<str>,
{
	let mut entries: Vec<String> = services
		.into_iter()
		.map(|name| format!("{}:127.0.0.1", name.as_ref()))
		.collect();
	entries.sort();
	entries
}

/// Build the `portmappings` list: every service's parsed ports, in sorted
/// order so the wire bytes are deterministic across runs. Sorted by
/// `(host_ip, host_port, container_port, protocol)`.
pub(in crate::backends::engine) fn portmappings_for_services<I>(
	services_ports: I,
) -> Vec<crate::libpod::types::container::PortMapping>
where
	I: IntoIterator<Item = Vec<ParsedPort>>,
{
	let mut ports: Vec<ParsedPort> = services_ports.into_iter().flatten().collect();
	ports.sort_by(|a, b| {
		(&a.host_ip, a.host_port, a.container_port, &a.protocol).cmp(&(
			&b.host_ip,
			b.host_port,
			b.container_port,
			&b.protocol,
		))
	});
	crate::ports::to_libpod(&ports)
}

/// The `userns_mode` every service agrees on, applied to the pod. Validation
/// refused the project before this runs when the services disagree, so the
/// first service's value is the project's.
pub(in crate::backends::engine) fn pod_userns(
	file: &crate::compose::types::ComposeFile,
) -> Option<&str> {
	file.services
		.values()
		.find_map(|s| s.userns_mode.as_deref())
}

/// The shared-memory size selected for a pod and the warning raised when the
/// services disagree about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PodShmSize {
	/// Size in bytes, or `None` when no service declares one.
	pub(crate) bytes: Option<i64>,
	/// Warning naming every declaring service and the selected size.
	pub(crate) warning: Option<String>,
}

/// Select the shared-memory size for a pod.
///
/// Podman mounts the pod's `/dev/shm` in every member and ignores the
/// member's own size. The largest declared size therefore wins, so no
/// service receives less shared memory than it asked for. Services that do
/// not declare `shm_size` do not participate in the disagreement.
pub(crate) fn pod_shm_size(file: &crate::compose::types::ComposeFile) -> PodShmSize {
	let mut declarations: Vec<(String, i64)> = file
		.services
		.iter()
		.filter_map(|(name, service)| {
			service
				.shm_size
				.as_deref()
				.and_then(crate::size::parse_memory)
				.map(|bytes| (name.clone(), bytes))
		})
		.collect();
	declarations.sort_by(|left, right| left.0.cmp(&right.0));

	let Some(bytes) = declarations.iter().map(|(_, bytes)| *bytes).max() else {
		return PodShmSize {
			bytes: None,
			warning: None,
		};
	};
	let disagreement = declarations.iter().any(|(_, value)| *value != bytes);
	let warning = disagreement.then(|| {
		let services = declarations
			.iter()
			.map(|(name, value)| format!("{name}={value}"))
			.collect::<Vec<_>>()
			.join(", ");
		format!(
			"x-podman-pod: shm_size: services disagree; the pod uses {bytes} bytes ({services})"
		)
	});
	PodShmSize {
		bytes: Some(bytes),
		warning,
	}
}

/// The pasta or slirp4netns `network_mode` the pod runs on, or `None` when the
/// pod uses the project networks.
pub(crate) fn pod_network_mode(file: &crate::compose::types::ComposeFile) -> Option<&str> {
	// Only a mode the pod can run on: every service declares the same one, it
	// is pasta or slirp4netns, and no service declares `networks:`. Anything
	// else is refused by `validate_pod_or_refuse` on `up`, and must not reach
	// a Quadlet `.pod` unit either, which is generated without that check.
	let mut modes = file.services.values().map(|s| s.network_mode.as_deref());
	let mode = modes.next()??;
	let agreed = modes.all(|m| m == Some(mode));
	let no_networks = file
		.services
		.values()
		.all(|s| s.networks.names().is_empty());
	(agreed && no_networks && crate::quadlet::is_rootless_user_mode(mode)).then_some(mode)
}

/// Whether a container whose pod is `pod_name` is where the file puts it: in the
/// project's pod when `x-podman-pod` is on, outside every pod when it is off.
pub(crate) fn membership_matches(
	file: &crate::compose::types::ComposeFile,
	project: &str,
	pod_name: &str,
) -> crate::error::Result<bool> {
	let in_pod = file
		.podman_pod()
		.map_err(crate::error::ComposeError::Unsupported)?;
	Ok(if in_pod {
		pod_name == project
	} else {
		pod_name.is_empty()
	})
}

/// What the services ask of the pod's networks, by the names the pod attaches
/// them under.
pub(crate) fn pod_network_options_of(
	file: &crate::compose::types::ComposeFile,
	project: &str,
) -> PodNetworkOptions {
	pod_network_options(file, &|key| {
		let config = file.networks.get(key).and_then(|c| c.as_ref());
		if config.and_then(|c| c.external).unwrap_or(false) {
			config
				.and_then(|c| c.name.clone())
				.unwrap_or_else(|| key.to_string())
		} else {
			crate::engine::network::resolve_network_name(key, file, project)
		}
	})
}

/// The networks the pod attaches: every non-external network the file declares,
/// under its resolved name, and the external ones under their own name. Each
/// attachment starts empty; `network_options::apply` then puts on it the
/// interface name, driver options, addresses, aliases and MAC address the
/// services agree on.
pub(in crate::backends::engine) fn pod_networks(
	file: &crate::compose::types::ComposeFile,
	project: &str,
) -> std::collections::HashMap<String, crate::libpod::types::container::PerNetworkOptions> {
	let mut nets: std::collections::HashMap<
		String,
		crate::libpod::types::container::PerNetworkOptions,
	> = std::collections::HashMap::new();
	for (key, config) in &file.networks {
		let external = config.as_ref().and_then(|c| c.external).unwrap_or(false);
		let name = if external {
			config
				.as_ref()
				.and_then(|c| c.name.clone())
				.unwrap_or_else(|| key.clone())
		} else {
			crate::engine::network::resolve_network_name(key, file, project)
		};
		nets.entry(name).or_default();
	}
	nets
}

/// Builds the pod request with a pre-computed hash so the recreate
/// path can keep the hash it just decided to set.
pub(in crate::backends::engine) fn build_pod_spec_with_hash(
	project: &str,
	file: &crate::compose::types::ComposeFile,
	parsed_ports: &[Vec<ParsedPort>],
	hash: &str,
) -> PodSpecGenerator {
	let mut labels = std::collections::HashMap::new();
	labels.insert(POD_PROJECT_LABEL.to_string(), project.to_string());
	labels.insert(POD_HASH_LABEL.to_string(), hash.to_string());
	// A pod on pasta or slirp4netns attaches to no network: libpod refuses
	// `networks` next to a non-bridge `netns`, even for a declared network that
	// no service uses.
	let networks = if pod_network_mode(file).is_some() {
		std::collections::HashMap::new()
	} else {
		let mut networks = pod_networks(file, project);
		network_options::apply(&mut networks, &pod_network_options_of(file, project));
		networks
	};
	// When every service agreed on a pasta/slirp4netns mode, the pod
	// runs on that mode and its members join. The bare mode and the
	// options are split the way the container spec does it, so libpod
	// sees the same shape it does for `podman run --network pasta:...`.
	let network_mode = pod_network_mode(file);
	let (netns, network_options) = match network_mode {
		Some(mode) => {
			let (bare, opts) = crate::engine::network::split_network_mode_options(mode);
			(
				Some(crate::libpod::types::container::Namespace::new(bare)),
				opts.map(|(bare, opts)| std::iter::once((bare.to_string(), opts)).collect())
					.unwrap_or_default(),
			)
		}
		None => (None, std::collections::HashMap::new()),
	};
	PodSpecGenerator {
		name: project.to_string(),
		labels,
		shared_namespaces: vec!["net".to_string()],
		shm_size: pod_shm_size(file).bytes,
		portmappings: portmappings_for_services(parsed_ports.iter().cloned()),
		netns: if network_mode.is_some() {
			netns
		} else if networks.is_empty() {
			None
		} else {
			Some(crate::libpod::types::container::Namespace::new("bridge"))
		},
		networks,
		network_options,
		hostadd: hostadd_for_services(file.services.keys()),
		userns: pod_userns(file).map(crate::libpod::types::container::Namespace::parse),
		// Podman's CLI defaults to `continue`, but that default comes from
		// `containers.conf` (`pod_exit_policy`). The Quadlet path does not
		// read `containers.conf` for this key, so a user who flipped the
		// default for the API path would see the two paths disagree on the
		// same project. Set it explicitly: the pod keeps running when the
		// last service container exits, on every path.
		exit_policy: Some("continue".to_string()),
	}
}
