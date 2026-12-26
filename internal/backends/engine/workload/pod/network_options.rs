//! The options services give the networks of an `x-podman-pod` project.
//!
//! The members of a pod share one network namespace, so a network is attached
//! once, to the pod, and not once per service. Podman applies an interface name
//! and the driver options of an attachment when the pod is created (measured on
//! Podman 6.2.0: `podman pod create --network net:interface_name=eth7` gives the
//! members an `eth7`). A service's own `interface_name` and `driver_opts` for a
//! network are therefore carried to the pod when the services that set them
//! agree, and refused when they do not.
//!
//! The static IPv4 and IPv6 addresses, the aliases and the MAC address of an
//! attachment are carried the same way when the services that set them agree.
//! They are refused when they do not: the one attachment has one address, one
//! MAC address and one alias list. The aliases are the ones the services
//! declare; the service name is not added to them.
//!
//! `priority` orders the attachments of one container. The pod's networks are
//! sent as a set, so it has nothing to order and is reported.

use std::collections::HashMap;

use sha2::{Digest, Sha256};

use crate::compose::types::ComposeFile;
use crate::libpod::types::container::PerNetworkOptions;

/// What the services ask of the pod's networks.
#[derive(Debug, Default)]
pub(crate) struct PodNetworkOptions {
	/// Per network, by the name the pod attaches it under: what every service
	/// that sets it agrees on.
	pub(crate) applied: Vec<(String, AppliedOptions)>,
	/// What could not be applied, one line each.
	pub(crate) warnings: Vec<String>,
	/// What the services disagree about in a way the pod cannot honour, one line
	/// each. The project is refused while any is present.
	pub(crate) conflicts: Vec<String>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct AppliedOptions {
	pub(crate) interface_name: Option<String>,
	pub(crate) driver_opts: HashMap<String, String>,
	/// The static IPv4 and IPv6 addresses, in that order.
	pub(crate) static_ips: Vec<String>,
	pub(crate) static_mac: Option<String>,
	/// The aliases the services declare, sorted.
	pub(crate) aliases: Vec<String>,
}

impl AppliedOptions {
	fn is_empty(&self) -> bool {
		self.interface_name.is_none()
			&& self.driver_opts.is_empty()
			&& self.static_ips.is_empty()
			&& self.static_mac.is_none()
			&& self.aliases.is_empty()
	}
}

impl PodNetworkOptions {
	/// The options applied to the network the pod attaches under `name`.
	#[cfg(test)]
	pub(crate) fn get(&self, name: &str) -> Option<&AppliedOptions> {
		self.applied
			.iter()
			.find(|(net, _)| net == name)
			.map(|(_, options)| options)
	}
}

/// Read the pod's network options out of the services. `resolve` turns a
/// compose network key into the name the pod attaches it under.
pub(crate) fn pod_network_options(
	file: &ComposeFile,
	resolve: &dyn Fn(&str) -> String,
) -> PodNetworkOptions {
	let mut out = PodNetworkOptions::default();
	for key in file.networks.keys() {
		let mut interface: Vec<(&str, &str)> = Vec::new();
		let mut driver_opts: Vec<(&str, &HashMap<String, String>)> = Vec::new();
		let mut ipv4: Vec<(&str, String)> = Vec::new();
		let mut ipv6: Vec<(&str, String)> = Vec::new();
		let mut mac: Vec<(&str, String)> = Vec::new();
		let mut aliases: Vec<(&str, Vec<String>)> = Vec::new();
		for (service, def) in &file.services {
			let Some(config) = def.networks.config_for(key) else {
				continue;
			};
			if let Some(name) = config.interface_name.as_deref() {
				interface.push((service, name));
			}
			if !config.driver_opts.is_empty() {
				driver_opts.push((service, &config.driver_opts));
			}
			if config.priority.is_some_and(|p| p != 0) {
				out.warnings.push(format!(
					"x-podman-pod: service \"{service}\": networks.{key}.priority orders the networks of one \
					 container and is not applied inside the pod; its networks are attached as a set"
				));
			}
			if let Some(address) = config.ipv4_address.as_deref() {
				ipv4.push((service, address.to_string()));
			}
			if let Some(address) = config.ipv6_address.as_deref() {
				ipv6.push((service, address.to_string()));
			}
			if let Some(address) = config.mac_address.as_deref() {
				mac.push((service, address.to_string()));
			}
			if let Some(list) = config.aliases.as_ref().filter(|list| !list.is_empty()) {
				let mut sorted = list.clone();
				sorted.sort();
				// The aliases are one set: a name given twice is the same alias.
				sorted.dedup();
				aliases.push((service, sorted));
			}
		}
		let mut applied = AppliedOptions::default();
		let conflicts = &mut out.conflicts;
		applied.interface_name =
			agreed(key, "interface_name", &interface, conflicts).map(str::to_string);
		applied.driver_opts = agreed(key, "driver_opts", &driver_opts, conflicts)
			.cloned()
			.unwrap_or_default();
		applied.static_ips = [
			agreed(key, "ipv4_address", &ipv4, conflicts),
			agreed(key, "ipv6_address", &ipv6, conflicts),
		]
		.into_iter()
		.flatten()
		.collect();
		applied.static_mac = agreed(key, "mac_address", &mac, conflicts);
		applied.aliases = agreed(key, "aliases", &aliases, conflicts).unwrap_or_default();
		if !applied.is_empty() {
			out.applied.push((resolve(key), applied));
		}
	}
	out
}

/// The one value every service that sets a field agrees on, or `None` when no
/// service sets it or they disagree. A disagreement is recorded in `conflicts`
/// with the names of the services.
fn agreed<T: PartialEq + Clone>(
	key: &str,
	field: &str,
	entries: &[(&str, T)],
	conflicts: &mut Vec<String>,
) -> Option<T> {
	let (_, first) = entries.first()?;
	if entries.iter().all(|(_, value)| value == first) {
		return Some(first.clone());
	}
	let who: Vec<&str> = entries.iter().map(|(service, _)| *service).collect();
	conflicts.push(format!(
		"x-podman-pod: networks.{key}.{field} differs between {}; the pod has one \
		 attachment, so the services that set it must agree",
		who.join(", ")
	));
	None
}

/// Fold the options into the hash of the pod. Apart from the hash itself so that
/// the code is written once, whoever hashes.
#[inline(never)]
pub(crate) fn hash_options(hasher: &mut Sha256, file: &ComposeFile) {
	let applied = pod_network_options(file, &str::to_string).applied;
	let mut options: Vec<String> = applied
		.iter()
		.map(|(net, o)| {
			// The driver options are a map with no order: each pair is hashed and
			// the digests are combined with XOR, which does not depend on the order.
			let mut pairs = [0u8; 32];
			for (key, value) in &o.driver_opts {
				let digest = Sha256::digest(format!("{key}\u{1}{value}"));
				pairs
					.iter_mut()
					.zip(digest)
					.for_each(|(acc, byte)| *acc ^= byte);
			}
			let mut fields = vec![
				net.clone(),
				o.interface_name.clone().unwrap_or_default(),
				pairs.iter().map(|b| format!("{b:02x}")).collect::<String>(),
			];
			// The addresses, MAC address and aliases enter only when there are some,
			// so an attachment without them keeps the hash it had.
			if !o.static_ips.is_empty() {
				fields.push(format!("ips={}", o.static_ips.join(",")));
			}
			if let Some(mac) = &o.static_mac {
				fields.push(format!("mac={mac}"));
			}
			if !o.aliases.is_empty() {
				fields.push(format!("aliases={}", o.aliases.join(",")));
			}
			fields.join("\u{1}")
		})
		.collect();
	options.sort();
	for line in options {
		hasher.update(b"network_options");
		hasher.update(line.as_bytes());
	}
}

/// Put the applied options on the pod's attachments.
pub(crate) fn apply(
	networks: &mut HashMap<String, PerNetworkOptions>,
	options: &PodNetworkOptions,
) {
	for (name, applied) in &options.applied {
		let Some(slot) = networks.get_mut(name) else {
			continue;
		};
		slot.interface_name.clone_from(&applied.interface_name);
		if !applied.driver_opts.is_empty() {
			slot.driver_opts = Some(applied.driver_opts.clone());
		}
		slot.static_ips.clone_from(&applied.static_ips);
		slot.static_mac.clone_from(&applied.static_mac);
		slot.aliases.clone_from(&applied.aliases);
	}
}

#[cfg(test)]
#[path = "network_options_tests.rs"]
mod tests;
