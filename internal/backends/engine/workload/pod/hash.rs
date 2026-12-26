//! Hash of the pod's mutable surface.
//!
//! The port set, network set, host entries, user namespace, network mode and
//! shared-memory size are fixed when the pod is created. A change to any of
//! them requires recreating the pod. Anything else (the service command, the
//! image, the labels) is a container-level concern and is covered by the
//! per-container `config_hash`.
//!
//! The collection inputs are sorted before serialisation, so two projects
//! with the same networks, ports or hosts declared in different orders hash
//! the same. The serialisation is the same canonical form
//! [`crate::engine::container::config_hash`] uses (round-trip through
//! `serde_json::Value` so map key order is deterministic), so a project
//! whose network list is reordered by the parser does not flap the hash.

use sha2::{Digest, Sha256};

use crate::compose::types::ComposeFile;
use crate::ports::ParsedPort;

/// Hash the pod's create-time surface into a stable 64-hex string, the way
/// the per-container `config_hash` hashes a service.
pub(crate) fn pod_config_hash(
	parsed_ports: &[Vec<ParsedPort>],
	file: &ComposeFile,
	project: &str,
) -> String {
	let mut hasher = Sha256::new();

	// Sorted port set: every parsed port of every service, sorted by
	// (host_ip, host_port, container_port, protocol).
	let mut ports: Vec<ParsedPort> = parsed_ports.iter().flatten().cloned().collect();
	ports.sort_by(|a, b| {
		(&a.host_ip, a.host_port, a.container_port, &a.protocol).cmp(&(
			&b.host_ip,
			b.host_port,
			b.container_port,
			&b.protocol,
		))
	});
	let ports_value = serde_json::to_value(&ports).expect("ports serialise");
	hasher.update(b"ports");
	hash_canon(&mut hasher, &ports_value);

	// Sorted network set: the names podup will pass to the pod's `networks`
	// map (declared networks, by their resolved names; external networks by
	// their own name).
	let mut networks: Vec<String> = file
		.networks
		.iter()
		.map(|(key, config)| {
			let external = config.as_ref().and_then(|c| c.external).unwrap_or(false);
			if external {
				config
					.as_ref()
					.and_then(|c| c.name.clone())
					.unwrap_or_else(|| key.clone())
			} else {
				key.clone()
			}
		})
		.collect();
	networks.sort();
	let networks_value = serde_json::to_value(&networks).expect("networks serialise");
	hasher.update(b"networks");
	hash_canon(&mut hasher, &networks_value);
	// A non-external network the file names differently from its default name
	// is attached under that name, so the name is part of the pod's identity.
	// Only the names that differ are folded in: a network named with its
	// default name keeps the hash it had.
	let mut renamed: Vec<(String, String)> = file
		.networks
		.iter()
		.filter(|&(_, config)| !config.as_ref().and_then(|c| c.external).unwrap_or(false))
		.map(|(key, _)| {
			let resolved = crate::engine::network::resolve_network_name(key, file, project);
			(key.clone(), resolved)
		})
		.filter(|(key, resolved)| {
			*resolved != crate::engine::network::default_network_name(key, project)
		})
		.collect();
	renamed.sort();
	if !renamed.is_empty() {
		let renamed_value = serde_json::to_value(&renamed).expect("network names serialise");
		hasher.update(b"network_names");
		hash_canon(&mut hasher, &renamed_value);
	}

	// Sorted host entries: one `<service>:127.0.0.1` per service.
	let mut hosts: Vec<String> = file
		.services
		.keys()
		.map(|s| format!("{s}:127.0.0.1"))
		.collect();
	hosts.sort();
	let hosts_value = serde_json::to_value(&hosts).expect("hosts serialise");
	hasher.update(b"hosts");
	hash_canon(&mut hasher, &hosts_value);
	// The pod's user namespace is fixed at create time, so a change to it is
	// a recreate.
	let userns_value = serde_json::to_value(super::pod_userns(file)).expect("userns serialises");
	hasher.update(b"userns");
	hash_canon(&mut hasher, &userns_value);
	// The pod's network mode is fixed at create time too. A project that
	// flips its agreed `network_mode` from unset to pasta (or from pasta to
	// slirp4netns, or adds `:options`) must recreate the pod so the new
	// namespace mode takes effect.
	let network_mode_value =
		serde_json::to_value(super::pod_network_mode(file)).expect("network_mode serialises");
	hasher.update(b"network_mode");
	hash_canon(&mut hasher, &network_mode_value);
	// The pod's shared-memory mount is fixed at create time. A change to the
	// selected size must recreate the pod so every member receives the new
	// size instead of the one mounted by the previous pod.
	let shm_size_value =
		serde_json::to_value(super::pod_shm_size(file).bytes).expect("shm_size serialises");
	hasher.update(b"shm_size");
	hash_canon(&mut hasher, &shm_size_value);
	// The interface names and driver options the pod attaches its networks with
	// are fixed at create time as well. They enter the hash only when there are
	// some, so a project without them keeps the hash its pod already carries and
	// is not recreated by an upgrade.
	super::network_options::hash_options(&mut hasher, file);

	hasher
		.finalize()
		.iter()
		.map(|b| format!("{b:02x}"))
		.collect()
}

/// Canonicalise through `serde_json::Value` so map keys sort
/// lexicographically, then fold the bytes into `hasher`. Folding the
/// `Value` rather than the original struct is what `config_hash` does for
/// the same reason: a `HashMap`-backed field would otherwise emit bytes in
/// an iteration-dependent order and flap the hash on every parse.
fn hash_canon(hasher: &mut Sha256, value: &serde_json::Value) {
	let bytes = serde_json::to_vec(value).expect("Value serialises");
	hasher.update(&bytes);
}
