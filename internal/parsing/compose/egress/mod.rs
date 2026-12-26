//! Generated egress proxies.
//!
//! A service that declares `x-podup-egress:` may connect only where its list
//! says. It is placed on internal networks only, and a proxy generated here is
//! the one container with a way out. The topology is the boundary: the proxy
//! variables are a convenience, since a program that ignores them has no
//! route at all.
//!
//! `add_proxies` runs once per load, after the user's file is validated. Every
//! name it needs is checked before anything is inserted: a name taken by
//! something podup did not generate is refused, and so is a generated item
//! that differs from what it would generate now. A proxy that `podup config`
//! wrote into the file is accepted when it matches, so a reload gives the same
//! file.

mod proxy;
mod rules_file;
mod service;
mod targets;

pub(crate) use targets::resolve_targets_for;
#[cfg(test)]
pub(crate) use targets::resolve_targets_scoped_with;

#[cfg(test)]
mod init_step_tests;
#[cfg(test)]
mod mod_tests;
#[cfg(test)]
mod names_tests;
#[cfg(test)]
mod no_proxy_tests;
#[cfg(test)]
mod record_tests;
#[cfg(test)]
mod reload_tests;
#[cfg(test)]
mod rules_file_tests;

use serde::Serialize;
use serde_yaml::Value;

use crate::compose::types::{
	ComposeFile, ConfigConfig, NetworkConfig, Service, REDACTED_PLACEHOLDER,
};
use crate::error::{ComposeError, Result};

/// The key that marks a service as a generated proxy. Its value is the name of
/// the service the proxy serves.
pub(crate) const MARK: &str = "x-podup-egress-proxy";

/// The prefixes of the two network families. A proxy service name must not
/// start with either, so no service name can read as a generated network.
const IN_PREFIX: &str = "egress-in-";
const OUT_PREFIX: &str = "egress-out-";

// The one place the proxy's image reference is written. It names the image by
// digest: the manifest list for linux/amd64 and linux/arm64 that the egress
// image workflow built, published and attested at the tag `egress-v0.1.1`.
// The digest is the one that run wrote to its summary. A new image is a new
// tag, a new run and a new digest here.
const IMAGE: &str = "ghcr.io/glyndor/podup-egress@sha256:2b43593d6a896a1680fe9b621f7b0fc6838063691602ac1825fe74607f61379b";

/// One proxy to generate: what it is and what it needs from the file.
struct Plan {
	owner: String,
	text: String,
	proxy: Service,
	with_env: bool,
}

/// Generate the egress proxies of every service that declares
/// `x-podup-egress:`, replacing the ones an earlier load left in the file.
pub(crate) fn add_proxies(file: &mut ComposeFile) -> Result<()> {
	refuse_init_steps_and_jobs(file)?;
	let mut plans = Vec::new();
	for (owner, svc) in file.services.iter().filter(|(_, svc)| svc.egress.is_some()) {
		plans.push(plan(owner, svc)?);
	}
	for plan in &plans {
		check_names(file, plan)?;
	}
	check_markers(file, &plans)?;
	let expected: Vec<(String, Vec<(String, String)>)> = plans
		.iter()
		.map(|plan| (plan.owner.clone(), synthesized(file, plan)))
		.collect();
	remove_generated(file, &expected);
	for plan in plans {
		insert(file, plan);
	}
	Ok(())
}

/// The proxy service of a service: `{owner}-egress`.
pub(crate) fn proxy_name(owner: &str) -> String {
	format!("{owner}-egress")
}

/// The internal network the proxy shares with its service.
fn in_net(owner: &str) -> String {
	format!("{IN_PREFIX}{owner}")
}

/// The outbound network of the proxy. It is its own, because two proxies on
/// one network would reach each other.
fn out_net(owner: &str) -> String {
	format!("{OUT_PREFIX}{owner}")
}

/// The config that carries the rules file.
fn config_name(owner: &str) -> String {
	format!("egress-{owner}")
}

/// The URL a client of `owner` uses to reach the proxy.
fn proxy_url(owner: &str) -> String {
	format!("http://{}:{}", proxy_name(owner), rules_file::LISTEN)
}

/// Init steps and jobs do not get a proxy in this version. A step that
/// declares a list other than its service's would run without the proxy it
/// names, so it is refused, and so is any job that declares a list.
fn refuse_init_steps_and_jobs(file: &ComposeFile) -> Result<()> {
	for (name, svc) in &file.services {
		for step in &svc.pre_start {
			if step.egress.is_some() && step.egress != svc.egress {
				return Err(unsupported(format!(
					"service '{}' has an init step (pre_start) whose x-podup-egress differs \
					 from its service's; this version enforces x-podup-egress on services, \
					 so give the step the service's list or remove it",
					crate::error::sanitize_name(name)
				)));
			}
		}
	}
	for (name, job) in &file.jobs {
		crate::compose::resolve::egress::refuse_job_egress(name, &job.service)?;
		for step in &job.service.pre_start {
			if step.egress.is_some() {
				return Err(unsupported(format!(
					"job '{}' has an init step (pre_start) that declares x-podup-egress; \
					 this version enforces x-podup-egress on services only",
					crate::error::sanitize_name(name)
				)));
			}
		}
	}
	Ok(())
}

/// The longest name a config can carry, and the rule its characters follow.
/// The engine applies the same rule to the configs it creates
/// (`objects::secrets::secret_name`), so a name refused here would be refused
/// there, after the proxy's files were already planned.
const MAX_CONFIG_NAME: usize = 128;

fn config_name_fits(name: &str) -> bool {
	!name.is_empty()
		&& name.len() <= MAX_CONFIG_NAME
		&& !name.starts_with('.')
		&& name
			.chars()
			.all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// Build what one declaring service needs: its rules text and its proxy.
fn plan(owner: &str, svc: &Service) -> Result<Plan> {
	if !config_name_fits(&config_name(owner)) {
		return Err(unsupported(format!(
			"service '{}' declares x-podup-egress, and its generated config name '{}' does not fit \
			 the engine's name rule (ASCII letters, digits, dash, underscore and dot, at most {} \
			 characters); rename the service",
			crate::error::sanitize_name(owner),
			crate::error::sanitize_name(&config_name(owner)),
			MAX_CONFIG_NAME
		)));
	}
	let rules = svc.egress.clone().unwrap_or_default();
	let text = rules_file::rules_file(owner, &rules)?;
	let with_env = rules.iter().any(|rule| rule.host.is_some());
	let proxy = proxy::build(owner, svc, &rules);
	if proxy_name(owner).starts_with(IN_PREFIX) || proxy_name(owner).starts_with(OUT_PREFIX) {
		return Err(taken(
			owner,
			&proxy_name(owner),
			"the proxy service name starts like a generated network; rename the service",
		));
	}
	Ok(Plan {
		owner: owner.to_string(),
		text,
		proxy,
		with_env,
	})
}

/// Refuse any name the proxy needs that is already taken. A proxy the file
/// already holds for this service is accepted only when it equals what would
/// be generated now, and the networks and config are accepted only together
/// with it. Nothing outside the proxy may be attached to its networks.
fn check_names(file: &ComposeFile, plan: &Plan) -> Result<()> {
	let owner = plan.owner.as_str();
	let proxy = proxy_name(owner);
	let twin_ok = match file.services.get(&proxy) {
		None => false,
		Some(svc) => {
			if svc.unknown.get(MARK).and_then(Value::as_str) != Some(owner) {
				return Err(taken(
					owner,
					&proxy,
					"a service with that name is not generated by podup",
				));
			}
			if !same_yaml(&service::without_record(svc), &plan.proxy) {
				return Err(differs(owner, &proxy));
			}
			true
		}
	};
	let internal = NetworkConfig {
		internal: Some(true),
		..Default::default()
	};
	check_network(file, owner, &in_net(owner), Some(&internal), twin_ok)?;
	check_network(file, owner, &out_net(owner), None, twin_ok)?;
	let config = config_name(owner);
	if let Some(cfg) = file.configs.get(&config) {
		// `podup config` redacts config contents. The rules are rebuilt from the
		// declaration on every load, so a redacted content is the generated one.
		let content = cfg.content.as_deref();
		let generated =
			content == Some(plan.text.as_str()) || content == Some(REDACTED_PLACEHOLDER);
		if twin_ok && !generated {
			return Err(differs(owner, &config));
		}
		if !twin_ok || !generated {
			return Err(taken(
				owner,
				&config,
				"a config with that name is not generated by podup, or differs from it",
			));
		}
	}
	// Init steps are containers too: each one is checked under its service's name.
	let steps = file
		.services
		.iter()
		.flat_map(|(name, svc)| svc.pre_start.iter().map(move |step| (name.clone(), step)));
	let containers: Vec<(String, &Service)> = file
		.services
		.iter()
		.map(|(name, svc)| (name.clone(), svc))
		.chain(
			file.jobs
				.iter()
				.map(|(name, job)| (name.clone(), &job.service)),
		)
		.chain(steps.map(|(name, step)| (format!("{name}/pre_start"), step)))
		.chain(file.jobs.iter().flat_map(|(name, job)| {
			let name = name.clone();
			job.service
				.pre_start
				.iter()
				.map(move |step| (format!("{name}/pre_start"), step))
		}))
		.collect();
	for (name, svc) in containers {
		let name = name.as_str();
		let attached = svc
			.networks
			.names()
			.into_iter()
			.any(|net| net == in_net(owner) || net == out_net(owner));
		if !attached {
			continue;
		}
		// The owner and its own init steps may join the inbound network, the way
		// `add_proxies` attaches them, but never the outbound one.
		let own_step = name.strip_suffix("/pre_start") == Some(owner);
		let allowed = name == proxy.as_str()
			|| ((name == owner || own_step) && twin_ok && !is_outbound(svc, owner));
		if !allowed {
			return Err(taken(
				owner,
				name,
				"a service other than the proxy is attached to its generated network",
			));
		}
	}
	Ok(())
}

/// True when `svc` is on the outbound network of `owner`.
fn is_outbound(svc: &Service, owner: &str) -> bool {
	svc.networks
		.names()
		.iter()
		.any(|net| *net == out_net(owner))
}

/// Check one generated network. When it exists, it must come with a matching
/// proxy, and it must equal what would be generated.
fn check_network(
	file: &ComposeFile,
	owner: &str,
	name: &str,
	expected: Option<&NetworkConfig>,
	twin_ok: bool,
) -> Result<()> {
	let Some(existing) = file.networks.get(name) else {
		return Ok(());
	};
	if !twin_ok {
		return Err(taken(
			owner,
			name,
			"a network with that name is not generated by podup",
		));
	}
	if !same_network(existing.as_ref(), expected) {
		return Err(differs(owner, name));
	}
	Ok(())
}

/// Two network definitions are the same when they serialize alike once the
/// name is set aside: `podup config` writes each top-level network's resolved
/// name, which the declaration never carries. A network whose only setting was
/// that name is a plain network, the same as an absent body.
fn same_network(existing: Option<&NetworkConfig>, expected: Option<&NetworkConfig>) -> bool {
	let plain = |net: Option<&NetworkConfig>| {
		let mut net = net.cloned().unwrap_or_default();
		net.name = None;
		serde_yaml::to_string(&net).ok()
	};
	plain(existing) == plain(expected)
}

/// Every service that carries the mark must be a proxy this load generates:
/// the mark is a string naming a declaring owner, the service is that owner's
/// `{owner}-egress`, and nothing is left over from an owner that no longer
/// declares a list. Refused before anything is removed, so a file with a
/// misplaced mark comes back unchanged.
fn check_markers(file: &ComposeFile, plans: &[Plan]) -> Result<()> {
	for (name, svc) in &file.services {
		if !svc.unknown.contains_key(MARK) {
			continue;
		}
		let Some(owner) = svc.unknown.get(MARK).and_then(Value::as_str) else {
			return Err(unsupported(format!(
				"service '{}' carries {MARK} with a value that is not an owner name; remove the mark",
				crate::error::sanitize_name(name)
			)));
		};
		if *name != proxy_name(owner) {
			return Err(unsupported(format!(
				"service '{}' carries {MARK} for '{}', but a generated proxy is named '{}'; remove the mark",
				crate::error::sanitize_name(name),
				crate::error::sanitize_name(owner),
				crate::error::sanitize_name(&proxy_name(owner))
			)));
		}
		if !plans.iter().any(|plan| plan.owner == owner) {
			return Err(unsupported(format!(
				"service '{}' is a generated egress proxy of '{}', which no longer declares x-podup-egress; remove the generated artifacts '{}' explicitly",
				crate::error::sanitize_name(name),
				crate::error::sanitize_name(owner),
				crate::error::sanitize_name(name)
			)));
		}
	}
	Ok(())
}

/// A generated proxy: its name, its owner, and the variables it recorded on it.
type MarkedProxy = (String, Option<String>, Vec<(String, String)>);

/// Remove every service marked as a generated proxy, with what it brought:
/// its networks, its config, and the links it made from its service. A proxy
/// whose service no longer declares the list goes the same way.
/// The variables `attach` would write for a plan now, with their values. A
/// record is honoured only for these: a name outside the managed set, or a value
/// the synthesis does not produce for this owner, is never acted on.
fn synthesized(file: &ComposeFile, plan: &Plan) -> Vec<(String, String)> {
	if !plan.with_env {
		return Vec::new();
	}
	let url = proxy_url(&plan.owner);
	let no_proxy = service::no_proxy_value(&no_proxy_names(file, &plan.owner));
	service::PROXY_VARS
		.iter()
		.map(|var| (var.to_string(), url.clone()))
		.chain(
			service::NO_PROXY_VARS
				.iter()
				.map(|var| (var.to_string(), no_proxy.clone())),
		)
		.collect()
}

fn remove_generated(file: &mut ComposeFile, expected: &[(String, Vec<(String, String)>)]) {
	let marked: Vec<MarkedProxy> = file
		.services
		.iter()
		.filter(|(_, svc)| svc.unknown.contains_key(MARK))
		.map(|(name, svc)| {
			let owner = svc
				.unknown
				.get(MARK)
				.and_then(Value::as_str)
				.map(str::to_string);
			let synthesized = owner
				.as_deref()
				.and_then(|owner| expected.iter().find(|(name, _)| name == owner))
				.map(|(_, values)| values.as_slice())
				.unwrap_or(&[]);
			(name.clone(), owner, service::recorded(svc, synthesized))
		})
		.collect();
	for (proxy, owner, added) in marked {
		file.services.shift_remove(&proxy);
		let Some(owner) = owner else {
			continue;
		};
		file.networks.shift_remove(&in_net(&owner));
		file.networks.shift_remove(&out_net(&owner));
		file.configs.shift_remove(&config_name(&owner));
		if let Some(svc) = file.services.get_mut(&owner) {
			service::detach(svc, &proxy, &in_net(&owner), &added);
		}
	}
}

/// Insert the proxy, its networks and config, and link the service to it.
fn insert(file: &mut ComposeFile, plan: Plan) {
	let owner = plan.owner.as_str();
	// The implicit `default` network routes out. An owner with no networks of its
	// own joins its generated inbound network only, so the proxy is its only route
	// out. This is decided before the names `NO_PROXY` lists, which are read off the
	// networks once that is final.
	if let Some(svc) = file.services.get_mut(owner) {
		if svc.networks.names() == ["default".to_string()] {
			svc.networks = crate::compose::types::ServiceNetworks::Empty;
		}
	}
	let no_proxy = no_proxy_names(file, owner);
	let (proxy, internal, outbound) = (proxy_name(owner), in_net(owner), out_net(owner));
	file.networks.insert(
		internal.clone(),
		Some(NetworkConfig {
			internal: Some(true),
			..Default::default()
		}),
	);
	file.networks.insert(outbound, None);
	file.configs.insert(
		config_name(owner),
		ConfigConfig {
			content: Some(plan.text),
			..Default::default()
		},
	);
	file.services.insert(proxy.clone(), plan.proxy);
	let owner_egress = file.services.get(owner).and_then(|svc| svc.egress.clone());
	let added = file
		.services
		.get_mut(owner)
		.map(|svc| {
			let added = service::attach(
				svc,
				&proxy,
				&internal,
				&proxy_url(owner),
				&no_proxy,
				plan.with_env,
			);
			// An init step with no networks of its own would join the default network,
			// which routes out, while its service does not. It joins the owner's internal
			// network instead, and gets the proxy variables only when it declares the same
			// list as its service.
			for step in svc
				.pre_start
				.iter_mut()
				.filter(|step| step.networks.names().is_empty())
			{
				let same_list = step.egress.is_some() && step.egress == owner_egress;
				service::attach(
					step,
					&proxy,
					&internal,
					&proxy_url(owner),
					&no_proxy,
					plan.with_env && same_list,
				);
			}
			added
		})
		.unwrap_or_default();
	if !added.is_empty() {
		if let Some(proxy_svc) = file.services.get_mut(&proxy) {
			service::record(proxy_svc, &added);
		}
	}
}

/// The other services that share a network with `owner`, in file order.
/// Generated proxies are not peers.
fn peers(file: &ComposeFile, owner: &str) -> Vec<String> {
	let Some(own) = file.services.get(owner) else {
		return Vec::new();
	};
	let mine = own.networks.names();
	file.services
		.iter()
		.filter(|(name, svc)| {
			name.as_str() != owner
				&& !svc.unknown.contains_key(MARK)
				&& svc.networks.names().iter().any(|net| mine.contains(net))
		})
		.map(|(name, _)| name.clone())
		.collect()
}

/// What `NO_PROXY` lists for `owner`: its peers, then the names of its `tcp:`
/// entries. A `tcp:` name is reached directly rather than through the proxy, so
/// a client that honours the proxy variables must not send it there. A name that
/// a `host:` entry reaches is left out, since `NO_PROXY` would send that entry's
/// names direct as well.
fn no_proxy_names(file: &ComposeFile, owner: &str) -> Vec<String> {
	let mut names = peers(file, owner);
	let rules = file
		.services
		.get(owner)
		.and_then(|svc| svc.egress.as_deref())
		.unwrap_or_default();
	for name in proxy::tcp_aliases(rules) {
		if !names.contains(&name) && !proxy::host_entry_reaches(&name, rules) {
			names.push(name);
		}
	}
	names
}

/// Two values are the same when they serialize to the same text.
fn same_yaml<A: Serialize + ?Sized, B: Serialize + ?Sized>(a: &A, b: &B) -> bool {
	serde_yaml::to_string(a).ok() == serde_yaml::to_string(b).ok()
}

fn taken(owner: &str, name: &str, reason: &str) -> ComposeError {
	unsupported(format!(
		"service '{}' declares x-podup-egress, and '{}' is needed for its egress proxy: {reason}; \
		 rename it",
		crate::error::sanitize_name(owner),
		crate::error::sanitize_name(name)
	))
}

fn differs(owner: &str, name: &str) -> ComposeError {
	unsupported(format!(
		"service '{}' declares x-podup-egress, and the generated '{}' in the file differs from \
		 what podup would generate now; remove it and load the file again",
		crate::error::sanitize_name(owner),
		crate::error::sanitize_name(name)
	))
}

fn unsupported(message: String) -> ComposeError {
	ComposeError::Unsupported(message)
}
