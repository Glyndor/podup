//! The changes a generated sidecar makes to the service it serves.
//!
//! Two kinds of sidecar are generated: the egress proxy, which is the only
//! route out of the service that declares it, and the ingress filter, which
//! stands in front of the service that declares it. Both join the service to
//! a network of their own, both are a dependency the service waits for, and
//! both are taken away again when the declaration goes away. The helpers live
//! here so the two write the same way.

pub(crate) mod ids;

use indexmap::IndexMap;
use serde::Serialize;

use crate::compose::pre_start::declared_steps;
use crate::compose::types::{
	ComposeFile, DependsOn, DependsOnCondition, NetworkConfig, Service, ServiceCondition,
	ServiceNetworks,
};
use crate::compose::{egress, ingress};
use crate::error::{ComposeError, Result};

/// Join `name` to the networks of a service. A service that names none joins
/// that network alone; one that names a list gets the name added; one that
/// names a map gets the name added with no address of its own.
pub(crate) fn attach_network(networks: &mut ServiceNetworks, name: &str) {
	match networks {
		ServiceNetworks::Empty => *networks = ServiceNetworks::List(vec![name.to_string()]),
		ServiceNetworks::List(names) => {
			if !names.iter().any(|n| n == name) {
				names.push(name.to_string());
			}
		}
		ServiceNetworks::Map(map) => {
			map.entry(name.to_string()).or_insert(None);
		}
	}
}

/// Drop `name` from the networks of a service. A field left with nothing in
/// it is absent again, as the author wrote it.
pub(crate) fn detach_network(networks: &mut ServiceNetworks, name: &str) {
	match networks {
		ServiceNetworks::Empty => {}
		ServiceNetworks::List(names) => names.retain(|n| n != name),
		ServiceNetworks::Map(map) => {
			map.shift_remove(name);
		}
	}
	if matches!(networks, ServiceNetworks::List(names) if names.is_empty())
		|| matches!(networks, ServiceNetworks::Map(map) if map.is_empty())
	{
		*networks = ServiceNetworks::Empty;
	}
}

/// Add `name` as a dependency that starts before the service does.
///
/// `restart` says whether the service is restarted when the sidecar is. An
/// author's own entry keeps its condition; only the restart is written.
pub(crate) fn add_dependency(depends: &mut DependsOn, name: &str, restart: Option<bool>) {
	let mut map: IndexMap<String, DependsOnCondition> = match std::mem::take(depends) {
		DependsOn::Empty => IndexMap::new(),
		DependsOn::List(names) => names
			.into_iter()
			.map(|name| (name, started(None)))
			.collect(),
		DependsOn::Map(map) => map,
	};
	match map.get_mut(name) {
		Some(entry) => entry.restart = restart,
		None => {
			map.insert(name.to_string(), started(restart));
		}
	}
	*depends = DependsOn::Map(map);
}

/// Remove the dependency `add_dependency` wrote for `name`.
///
/// An entry the author wrote is left alone: it is not the one the sidecar
/// added, and the author may mean it. The list form cannot hold a condition,
/// so there the name alone is dropped. A field left with nothing in it is
/// absent again, as the author wrote it.
pub(crate) fn remove_dependency(depends: &mut DependsOn, name: &str, restart: Option<bool>) {
	match depends {
		DependsOn::Map(map) => {
			if map
				.get(name)
				.is_some_and(|entry| is_generated(entry, restart))
			{
				map.shift_remove(name);
			}
		}
		DependsOn::List(names) => names.retain(|n| n != name),
		DependsOn::Empty => {}
	}
	if matches!(depends, DependsOn::List(names) if names.is_empty())
		|| matches!(depends, DependsOn::Map(map) if map.is_empty())
	{
		*depends = DependsOn::Empty;
	}
}

/// True for the entry `add_dependency` writes: started, with the restart the
/// caller asked for and nothing else.
fn is_generated(entry: &DependsOnCondition, restart: Option<bool>) -> bool {
	entry.condition == ServiceCondition::ServiceStarted
		&& entry.restart == restart
		&& entry.required.is_none()
}

/// The entry of a dependency that starts before the service does.
fn started(restart: Option<bool>) -> DependsOnCondition {
	DependsOnCondition {
		condition: ServiceCondition::ServiceStarted,
		restart,
		required: None,
	}
}

/// Two values are the same when both serialize, to the same text. A value that
/// does not serialize is the same as nothing.
pub(crate) fn same_yaml<A: Serialize + ?Sized, B: Serialize + ?Sized>(a: &A, b: &B) -> bool {
	matches!(
		(serde_yaml::to_string(a), serde_yaml::to_string(b)),
		(Ok(a), Ok(b)) if a == b
	)
}

/// The longest name a config can carry, and the rule its characters follow.
/// The engine applies the same rule to the configs it creates
/// (`objects::secrets::secret_name`), so a name refused here would be refused
/// there, after the files of the sidecar were already planned.
pub(crate) const MAX_CONFIG_NAME: usize = 128;

/// Whether a config name is one the engine can carry.
pub(crate) fn config_name_fits(name: &str) -> bool {
	!name.is_empty()
		&& name.len() <= MAX_CONFIG_NAME
		&& !name.starts_with('.')
		&& name
			.chars()
			.all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// The error builders a sidecar's network check reports with. Each sidecar
/// keeps its own, so its refusals keep their own text.
pub(crate) struct Refusals {
	/// A name the network needs is held by something podup did not generate.
	pub(crate) taken: fn(&str, &str, &str) -> ComposeError,
	/// A generated network differs from what podup would generate now.
	pub(crate) differs: fn(&str, &str) -> ComposeError,
}

/// Check one generated network. When it exists, it must come with a matching
/// sidecar, and it must equal what would be generated.
pub(crate) fn check_network(
	file: &ComposeFile,
	owner: &str,
	name: &str,
	expected: Option<&NetworkConfig>,
	twin_ok: bool,
	refusals: &Refusals,
) -> Result<()> {
	let Some(existing) = file.networks.get(name) else {
		return Ok(());
	};
	if !twin_ok {
		return Err((refusals.taken)(
			owner,
			name,
			"a network with that name is not generated by podup",
		));
	}
	if !same_network(existing.as_ref(), expected) {
		return Err((refusals.differs)(owner, name));
	}
	Ok(())
}

/// Two network definitions are the same when they serialize alike once the
/// name is set aside: `podup config` writes each top-level network's resolved
/// name, which the declaration never carries. A network whose only setting was
/// that name is a plain network, the same as an absent body.
pub(crate) fn same_network(
	existing: Option<&NetworkConfig>,
	expected: Option<&NetworkConfig>,
) -> bool {
	let plain = |net: Option<&NetworkConfig>| {
		let mut net = net.cloned().unwrap_or_default();
		net.name = None;
		serde_yaml::to_string(&net).ok()
	};
	plain(existing) == plain(expected)
}

/// A generated network and the containers that may join it.
pub(crate) struct Member {
	/// The network, as the file names it.
	pub(crate) network: String,
	/// The containers that may join it, under the names `containers` reports.
	pub(crate) allowed: Vec<String>,
}

/// Every container of the file under the name a refusal reports it with: the
/// services, then the jobs, then the init steps of the services and then of
/// the jobs. An init step is named `<owner>/pre_start`.
pub(crate) fn containers(file: &ComposeFile) -> Vec<(String, &Service)> {
	let services = file.services.iter().map(|(name, svc)| (name.clone(), svc));
	let jobs = file
		.jobs
		.iter()
		.map(|(name, job)| (name.clone(), &job.service));
	let service_steps = file.services.iter().flat_map(|(name, svc)| {
		declared_steps(name, svc)
			.into_iter()
			.map(move |(_, step)| (format!("{name}/pre_start"), step))
	});
	let job_steps = file.jobs.iter().flat_map(|(name, job)| {
		declared_steps(name, &job.service)
			.into_iter()
			.map(move |(_, step)| (format!("{name}/pre_start"), step))
	});
	services
		.chain(jobs)
		.chain(service_steps)
		.chain(job_steps)
		.collect()
}

/// Refuse a container of the file that joins a generated network it is not
/// listed for. Every container is walked, init steps and jobs included, so
/// none of them can reach a network by being a step or a job. `refuse` builds
/// the refusal from the container's name and the network's name.
pub(crate) fn check_members(
	file: &ComposeFile,
	members: &[Member],
	refuse: &dyn Fn(&str, &str) -> ComposeError,
) -> Result<()> {
	for (name, svc) in containers(file) {
		let networks = svc.networks.names();
		for member in members {
			let attached = networks.contains(&member.network);
			if attached && !member.allowed.contains(&name) {
				return Err(refuse(&name, &member.network));
			}
		}
	}
	Ok(())
}

/// Whether the container name `container` is a replica of the container
/// `name`. The engine names a replica `{project}-{name}-{index}`, with the
/// index counting from 1, so the name is matched as the end of what comes
/// before the last dash, and the index is the digits after it.
fn is_replica_of(container: &str, name: &str) -> bool {
	let Some((stem, index)) = container.rsplit_once('-') else {
		return false;
	};
	!index.is_empty()
		&& index.bytes().all(|b| b.is_ascii_digit())
		&& stem.ends_with(&format!("-{name}"))
}

/// Refuse a container of the file that takes the network namespace of the
/// generated container `generated`. Such a container is on every network the
/// generated one is on, whatever its own `networks:` says. The namespace is
/// named either by `service:<generated>` or by `container:` with a replica of
/// it, `{project}-{generated}-{index}`, for any index. The project is not
/// checked, so `container:legacy-<generated>-1` of another project is refused
/// too: the file does not tell the two apart.
///
/// A container that takes the namespace of the service the sidecar stands in
/// front of is not refused here. For the network it is that service: it
/// reaches the service on loopback anyway, and its way out is the same proxy.
/// `refuse` builds the refusal from the container's name.
pub(crate) fn check_namespace(
	file: &ComposeFile,
	generated: &str,
	refuse: &dyn Fn(&str) -> ComposeError,
) -> Result<()> {
	for (name, svc) in containers(file) {
		let Some(mode) = svc.network_mode.as_deref() else {
			continue;
		};
		let takes = mode == format!("service:{generated}")
			|| mode
				.strip_prefix("container:")
				.is_some_and(|container| is_replica_of(container, generated));
		if takes {
			return Err(refuse(&name));
		}
	}
	Ok(())
}

/// A network podup generates for a service that declares a filter or a proxy:
/// its key in the file, the service it belongs to, and what it is for, as a
/// refusal names it.
pub(crate) struct Generated {
	/// The key of the network in the file.
	pub(crate) network: String,
	/// The service that declares the filter or the proxy.
	pub(crate) owner: String,
	/// `ingress filter` or `egress proxy`.
	pub(crate) what: &'static str,
}

/// The networks podup generates for every service of the file that declares a
/// filter or a proxy. The keys come from the declarations, so the list is the
/// same before the networks exist and after they are read back.
pub(crate) fn generated_networks(file: &ComposeFile) -> Vec<Generated> {
	let mut networks = Vec::new();
	for (owner, svc) in &file.services {
		if svc.ingress.is_some() {
			networks.push(generated(ingress::in_net(owner), owner, "ingress filter"));
			networks.push(generated(ingress::pub_net(owner), owner, "ingress filter"));
		}
		if svc.egress.is_some() {
			networks.push(generated(egress::in_net(owner), owner, "egress proxy"));
			networks.push(generated(egress::out_net(owner), owner, "egress proxy"));
		}
	}
	networks
}

fn generated(network: String, owner: &str, what: &'static str) -> Generated {
	Generated {
		network,
		owner: owner.to_string(),
		what,
	}
}

/// The key prefixes of the networks podup generates, with what each is for.
/// A key that has one of them and an owner after it has the shape of a
/// generated network.
fn prefixes() -> [(String, &'static str); 4] {
	[
		(ingress::in_net(""), "ingress filter"),
		(ingress::pub_net(""), "ingress filter"),
		(egress::in_net(""), "egress proxy"),
		(egress::out_net(""), "egress proxy"),
	]
}

/// A generated network whose `name:` is not the one podup gives it.
fn own_name(net: &Generated, name: &str) -> String {
	format!(
		"the network '{}' of '{}' is '{}': the {} keeps no name, or one that ends in '_{}' after something; remove its name or change it",
		crate::error::sanitize_name(&net.network),
		crate::error::sanitize_name(&net.owner),
		crate::error::sanitize_name(name),
		net.what,
		crate::error::sanitize_name(&net.network)
	)
}

/// Two generated networks that carry one live name, or one that ends in the
/// key of the other, which has none.
fn shared(first: &Generated, second: &Generated, live: &str) -> String {
	format!(
		"the networks '{}' of '{}' and '{}' of '{}' are both '{}', one live network: rename one of them",
		crate::error::sanitize_name(&first.network),
		crate::error::sanitize_name(&first.owner),
		crate::error::sanitize_name(&second.network),
		crate::error::sanitize_name(&second.owner),
		crate::error::sanitize_name(live)
	)
}

fn ends_in(named: &Generated, unnamed: &Generated, live: &str) -> String {
	format!(
		"the network '{}' of '{}' is '{}', which ends in '_{}': the network '{}' of '{}' has no name, and the engine gives it a live name ending in that key; rename one of them",
		crate::error::sanitize_name(&named.network),
		crate::error::sanitize_name(&named.owner),
		crate::error::sanitize_name(live),
		crate::error::sanitize_name(&unnamed.network),
		crate::error::sanitize_name(&unnamed.network),
		crate::error::sanitize_name(&unnamed.owner)
	)
}

/// A network of the file, not generated, whose live name is one podup gives a
/// generated network.
fn clash(key: &str, live: &str, generated: &Generated) -> String {
	let joiners = if generated.what == "ingress filter" {
		"only the filter and the service may join it"
	} else {
		"only the proxy and the service may join it"
	};
	format!(
		"the network '{}' is '{}', the live network of the {} of '{}': {joiners}; use another network",
		crate::error::sanitize_name(key),
		crate::error::sanitize_name(live),
		generated.what,
		crate::error::sanitize_name(&generated.owner)
	)
}

/// A network with the shape of a generated one for an owner that declares
/// neither a filter nor a proxy.
fn shape(key: &str, what: &str, owner: &str) -> String {
	format!(
		"the network '{}' has the name of the {} of '{}', and a network with that name is not generated by podup: '{}' declares neither x-podup-ingress nor x-podup-egress; rename the network",
		crate::error::sanitize_name(key),
		what,
		crate::error::sanitize_name(owner),
		crate::error::sanitize_name(owner)
	)
}

/// Refuse the live names of the networks of the file when two of them collide.
/// `generated` holds every network podup generates for the file, of both kinds
/// and every owner, so a collision between two owners is seen as well.
///
/// A generated network carries no `name:`, or one that ends with `_{its own
/// key}` after something, which is what `podup config` writes. Two generated
/// networks never share a live name, and a live name ending in another
/// generated key is refused when that network has no name. Any other network
/// is refused when its live name ends with `_{generated network}`, and a
/// network with the shape of a generated one is refused when its owner declares
/// neither a filter nor a proxy. `refuse` builds the refusal from the message.
pub(crate) fn check_live_names(
	file: &ComposeFile,
	generated: &[Generated],
	refuse: &dyn Fn(String) -> ComposeError,
) -> Result<()> {
	let named = |key: &str| {
		file.networks
			.get(key)
			.and_then(|net| net.as_ref())
			.and_then(|net| net.name.as_deref())
	};
	for net in generated {
		let Some(name) = named(&net.network) else {
			continue;
		};
		let own = name
			.strip_suffix(&format!("_{}", net.network))
			.is_some_and(|before| !before.is_empty());
		if !own {
			return Err(refuse(own_name(net, name)));
		}
	}
	for first in generated {
		for second in generated {
			if first.network == second.network {
				continue;
			}
			match (named(&first.network), named(&second.network)) {
				(Some(a), Some(b)) if a == b => return Err(refuse(shared(first, second, b))),
				(Some(a), None) if a.ends_with(&format!("_{}", second.network)) => {
					return Err(refuse(ends_in(first, second, a)));
				}
				_ => {}
			}
		}
	}
	for (key, net) in &file.networks {
		if generated.iter().any(|gen| gen.network == *key) {
			continue;
		}
		let default = NetworkConfig::default();
		let net = net.as_ref().unwrap_or(&default);
		let live = match (net.name.as_deref(), net.external) {
			(Some(name), _) => name.to_string(),
			(None, Some(true)) => key.clone(),
			// Without a name the engine gives `{project}_{key}`.
			(None, _) => format!("<project>_{key}"),
		};
		if let Some(gen) = generated
			.iter()
			.find(|gen| live.ends_with(&format!("_{}", gen.network)))
		{
			return Err(refuse(clash(key, &live, gen)));
		}
	}
	for key in file.networks.keys() {
		if generated.iter().any(|gen| gen.network == *key) {
			continue;
		}
		for (prefix, what) in prefixes() {
			let Some(owner) = key.strip_prefix(prefix.as_str()) else {
				continue;
			};
			if !owner.is_empty() && !generated.iter().any(|gen| gen.owner == owner) {
				return Err(refuse(shape(key, what, owner)));
			}
		}
	}
	Ok(())
}

#[cfg(test)]
#[path = "sidecar_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "sidecar_namespace_tests.rs"]
mod namespace_tests;

#[cfg(test)]
#[path = "sidecar_live_names_tests.rs"]
mod live_names_tests;
