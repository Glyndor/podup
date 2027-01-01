//! The ingress filter a service declares with `x-podup-ingress:`.
//!
//! The declaration names the policy the filter reads, the port of the service
//! it stands in front of, the address it publishes on, the pack of rules it
//! starts from, and the limits it runs under. This module holds the names the
//! generated filter needs and the checks the declaration has to pass.

pub(crate) mod validate;

mod image;

mod policy_text;
mod service;

use std::path::Path;

use serde_yaml::Value;

use crate::compose::pre_start::declared_steps;
use crate::compose::sidecar;
use crate::compose::types::{
	ComposeFile, ConfigConfig, NetworkConfig, Service, REDACTED_PLACEHOLDER,
};
use crate::error::{ComposeError, Result};

use image::IMAGE;

/// The key that marks a service as the generated ingress filter of another.
/// Its value is the name of the service the filter stands in front of.
pub(crate) const MARK: &str = "x-podup-ingress-proxy";

/// The port the filter listens on inside its container. The published address
/// of the declaration is the port on the host; this one is the port in the
/// container.
pub(crate) const LISTEN: u16 = 8080;

/// The service that fronts `owner`: `<owner>-ingress`.
pub(crate) fn filter_name(owner: &str) -> String {
	format!("{owner}-ingress")
}

/// The network the filter shares with its service: `ingress-in-<owner>`.
pub(crate) fn in_net(owner: &str) -> String {
	format!("ingress-in-{owner}")
}

/// The network the filter publishes on: `ingress-pub-<owner>`.
pub(crate) fn pub_net(owner: &str) -> String {
	format!("ingress-pub-{owner}")
}

/// The config that carries the effective policy: `ingress-<owner>`.
pub(crate) fn config_name(owner: &str) -> String {
	format!("ingress-{owner}")
}

/// One filter to generate: what it is and what it needs from the file.
struct Plan {
	/// The service the filter stands in front of.
	owner: String,
	/// The effective policy the filter reads.
	text: String,
	/// The filter itself.
	filter: Service,
}

/// Generate the ingress filters of every service that declares
/// `x-podup-ingress:`, replacing the ones an earlier load left in the file.
///
/// Every name the filter needs is checked before anything is inserted: a name
/// taken by something podup did not generate is refused, and so is a
/// generated item that differs from what it would generate now. A filter that
/// `podup config` wrote into the file is accepted when it matches, so a
/// reload gives the same file.
pub(crate) fn add_ingress(file: &mut ComposeFile, base_dir: &Path) -> Result<()> {
	refuse_jobs_and_steps(file)?;
	check_markers(file)?;
	let mut plans = Vec::new();
	for (owner, svc) in file
		.services
		.iter()
		.filter(|(_, svc)| svc.ingress.is_some())
	{
		plans.push(plan(owner, svc, base_dir)?);
	}
	for plan in &plans {
		check_names(file, plan)?;
	}
	sidecar::check_live_names(file, &sidecar::generated_networks(file), &|text| {
		ComposeError::Invalid(text)
	})?;
	remove_generated(file);
	for plan in plans {
		insert(file, plan);
	}
	Ok(())
}

/// A job or an init step does not get a filter in this version: the filter
/// stands in front of a service, and the declaration is refused, naming the
/// container that carries it.
fn refuse_jobs_and_steps(file: &ComposeFile) -> Result<()> {
	for (name, service) in &file.services {
		for (step_name, step) in crate::compose::pre_start::declared_steps(name, service) {
			if step.ingress.is_some() {
				return Err(ComposeError::Invalid(format!(
					"service '{}' x-podup-ingress: is supported on services only",
					crate::error::sanitize_name(&step_name)
				)));
			}
		}
	}
	for (name, job) in &file.jobs {
		if job.service.ingress.is_some() {
			return Err(ComposeError::Invalid(format!(
				"job '{}' x-podup-ingress: is supported on services only",
				crate::error::sanitize_name(name)
			)));
		}
	}
	Ok(())
}

/// Build what one declaring service needs: its effective policy and its
/// filter.
fn plan(owner: &str, svc: &Service, base_dir: &Path) -> Result<Plan> {
	let spec = svc
		.ingress
		.as_ref()
		.expect("the service declares the filter");
	let config = config_name(owner);
	if !sidecar::config_name_fits(&config) {
		return Err(taken(
			owner,
			&config,
			"the generated config name does not fit the engine's name rule (ASCII letters, digits, dash, underscore and dot, at most 128 characters); rename the service",
		));
	}
	let text = policy_text::build(owner, spec, base_dir)?;
	let filter = service::build(owner, svc, spec);
	Ok(Plan {
		owner: owner.to_string(),
		text,
		filter,
	})
}

/// Refuse any name the filter needs that is already taken. A filter the file
/// already holds for this service is accepted only when it equals what would
/// be generated now, and the networks and the config are accepted only
/// together with it.
fn check_names(file: &ComposeFile, plan: &Plan) -> Result<()> {
	let owner = plan.owner.as_str();
	let filter = filter_name(owner);
	// A job runs under its own container name, so a job with the filter's name
	// takes it too.
	if file.jobs.contains_key(&filter) {
		return Err(taken(
			owner,
			&filter,
			"a job with that name is not generated by podup",
		));
	}
	let twin_ok = match file.services.get(&filter) {
		None => false,
		Some(svc) => {
			if svc.unknown.get(MARK).and_then(Value::as_str) != Some(owner) {
				return Err(taken(
					owner,
					&filter,
					"a service with that name is not generated by podup",
				));
			}
			if !sidecar::same_yaml(svc, &plan.filter) {
				return Err(differs(owner, &filter));
			}
			true
		}
	};
	let internal = NetworkConfig {
		internal: Some(true),
		..Default::default()
	};
	sidecar::check_network(
		file,
		owner,
		&in_net(owner),
		Some(&internal),
		twin_ok,
		&REFUSALS,
	)?;
	sidecar::check_network(file, owner, &pub_net(owner), None, twin_ok, &REFUSALS)?;
	let config = config_name(owner);
	if let Some(cfg) = file.configs.get(&config) {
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
	sidecar::check_namespace(file, &filter, &|container| namespace(owner, container))?;
	// The filter and its service may join the inbound network, and only the
	// filter the published one. Any other container that names one is refused.
	// The owner's init steps run on the service's networks, so they join it too.
	let members = [
		sidecar::Member {
			network: in_net(owner),
			allowed: vec![
				filter.clone(),
				owner.to_string(),
				format!("{owner}/pre_start"),
			],
		},
		sidecar::Member {
			network: pub_net(owner),
			allowed: vec![filter],
		},
	];
	sidecar::check_members(file, &members, &|name, network| {
		attached(owner, name, network)
	})
}

/// The refusal for a container that takes the network namespace of the
/// filter of `owner`, and with it every network the filter is on.
fn namespace(owner: &str, container: &str) -> ComposeError {
	ComposeError::Invalid(format!(
		"'{}' shares the network namespace of the ingress filter of '{}', so it would be on both of its networks: only the filter and the service may join them; remove its network_mode",
		crate::error::sanitize_name(container),
		crate::error::sanitize_name(owner)
	))
}

/// The refusal for a container that joins a network podup generates for the
/// filter without being listed for it.
fn attached(owner: &str, container: &str, network: &str) -> ComposeError {
	let who = if network == in_net(owner) {
		"only the filter and the service may join it"
	} else {
		"only the filter may join it"
	};
	ComposeError::Invalid(format!(
		"'{}' is attached to '{}', which podup generates for the ingress filter of '{}': {who}; remove it from that network",
		crate::error::sanitize_name(container),
		crate::error::sanitize_name(network),
		crate::error::sanitize_name(owner)
	))
}

/// Every service that carries the mark must be the filter of a service that
/// still declares one: the mark names the owner, the service is that owner's
/// `<owner>-ingress`, and nothing is left over from an owner that no longer
/// declares one. A job and an init step never carry the mark. Refused before
/// any policy file is read and before anything is removed, so a file with a
/// misplaced mark comes back unchanged.
fn check_markers(file: &ComposeFile) -> Result<()> {
	for (name, svc) in &file.services {
		if !svc.unknown.contains_key(MARK) {
			continue;
		}
		let Some(owner) = svc.unknown.get(MARK).and_then(Value::as_str) else {
			return Err(not_an_owner(name));
		};
		if *name != filter_name(owner) {
			return Err(wrong_mark(name, owner));
		}
		if !file
			.services
			.get(owner)
			.is_some_and(|svc| svc.ingress.is_some())
		{
			return Err(ComposeError::Invalid(format!(
				"service '{}' is a generated ingress filter of '{}', which no longer declares x-podup-ingress; remove the generated artifacts '{}' explicitly",
				crate::error::sanitize_name(name),
				crate::error::sanitize_name(owner),
				crate::error::sanitize_name(name)
			)));
		}
	}
	for (name, job) in &file.jobs {
		refuse_mark_on_job_or_step(name, &job.service)?;
		for (_, step) in declared_steps(name, &job.service) {
			refuse_mark_on_job_or_step(&format!("{name}/pre_start"), step)?;
		}
	}
	for (name, svc) in &file.services {
		for (_, step) in declared_steps(name, svc) {
			refuse_mark_on_job_or_step(&format!("{name}/pre_start"), step)?;
		}
	}
	Ok(())
}

/// Refuse the mark on a job, or on an init step of a service or a job, with
/// the message a service with a wrong mark gets.
fn refuse_mark_on_job_or_step(name: &str, svc: &Service) -> Result<()> {
	let Some(value) = svc.unknown.get(MARK) else {
		return Ok(());
	};
	match value.as_str() {
		Some(owner) => Err(wrong_mark(name, owner)),
		None => Err(not_an_owner(name)),
	}
}

/// The mark holds a value that is not an owner's name.
fn not_an_owner(name: &str) -> ComposeError {
	ComposeError::Invalid(format!(
		"service '{}' carries {MARK} with a value that is not an owner name; remove the mark",
		crate::error::sanitize_name(name)
	))
}

/// The mark names an owner, but the container it is on is not that owner's filter.
fn wrong_mark(name: &str, owner: &str) -> ComposeError {
	ComposeError::Invalid(format!(
		"service '{}' carries {MARK} for '{}', but a generated filter is named '{}'; remove the mark",
		crate::error::sanitize_name(name),
		crate::error::sanitize_name(owner),
		crate::error::sanitize_name(&filter_name(owner))
	))
}

/// Whether `service`, under the name `name`, is the filter podup generates for
/// the service that declares it: the mark names an owner, the name is that
/// owner's filter, and the owner declares one.
pub(super) fn is_generated_filter(file: &ComposeFile, name: &str, service: &Service) -> bool {
	let Some(owner) = service.unknown.get(MARK).and_then(Value::as_str) else {
		return false;
	};
	name == filter_name(owner)
		&& file
			.services
			.get(owner)
			.is_some_and(|svc| svc.ingress.is_some())
}

/// Remove every service marked as a generated filter, with what it brought:
/// its networks, its config, and the link it made from its service. A filter
/// whose service no longer declares one goes the same way.
fn remove_generated(file: &mut ComposeFile) {
	let marked: Vec<(String, Option<String>)> = file
		.services
		.iter()
		.filter(|(_, svc)| svc.unknown.contains_key(MARK))
		.map(|(name, svc)| {
			let owner = svc
				.unknown
				.get(MARK)
				.and_then(Value::as_str)
				.map(str::to_string);
			(name.clone(), owner)
		})
		.collect();
	for (filter, owner) in marked {
		file.services.shift_remove(&filter);
		let Some(owner) = owner else {
			continue;
		};
		file.networks.shift_remove(&in_net(&owner));
		file.networks.shift_remove(&pub_net(&owner));
		file.configs.shift_remove(&config_name(&owner));
		if let Some(svc) = file.services.get_mut(&owner) {
			sidecar::detach_network(&mut svc.networks, &in_net(&owner));
			sidecar::remove_dependency(&mut svc.depends_on, &filter_name(&owner), None);
		}
	}
}

/// Insert the filter, its networks and its config, and link the service to it.
fn insert(file: &mut ComposeFile, plan: Plan) {
	let owner = plan.owner.as_str();
	file.networks.insert(
		in_net(owner),
		Some(NetworkConfig {
			internal: Some(true),
			..Default::default()
		}),
	);
	file.networks.insert(pub_net(owner), None);
	file.configs.insert(
		config_name(owner),
		ConfigConfig {
			content: Some(plan.text),
			generated: true,
			..Default::default()
		},
	);
	file.services.insert(filter_name(owner), plan.filter);
	if let Some(svc) = file.services.get_mut(owner) {
		// The implicit `default` network is shared with every service that names
		// none of its own, and it routes out. An owner that names only that network
		// leaves it, and joins its generated inbound network alone. An owner that
		// names networks of its own keeps them: a service on one of those networks
		// reaches the owner without passing the filter. The filter guards the
		// published address; the networks the owner keeps are the file's own choice.
		if svc.networks.names() == ["default".to_string()] {
			svc.networks = crate::compose::types::ServiceNetworks::Empty;
		}
		sidecar::attach_network(&mut svc.networks, &in_net(owner));
		sidecar::add_dependency(&mut svc.depends_on, &filter_name(owner), None);
	}
}

/// A name the filter needs is taken by something podup did not generate.
/// The builders the shared network check reports its refusals with.
const REFUSALS: sidecar::Refusals = sidecar::Refusals { taken, differs };

fn taken(owner: &str, name: &str, reason: &str) -> ComposeError {
	ComposeError::Invalid(format!(
		"service '{}' declares x-podup-ingress, and '{}' is needed for its ingress filter: {reason}; \
		 rename it",
		crate::error::sanitize_name(owner),
		crate::error::sanitize_name(name)
	))
}

/// A generated item in the file differs from what podup would generate now.
fn differs(owner: &str, name: &str) -> ComposeError {
	ComposeError::Invalid(format!(
		"service '{}' declares x-podup-ingress, and the generated '{}' in the file differs from \
		 what podup would generate now; remove it and load the file again",
		crate::error::sanitize_name(owner),
		crate::error::sanitize_name(name)
	))
}

#[cfg(test)]
#[path = "mod_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "check_names_tests.rs"]
mod check_names_tests;

#[cfg(test)]
#[path = "reload_tests.rs"]
mod reload_tests;

#[cfg(test)]
#[path = "member_tests.rs"]
mod member_tests;

#[cfg(test)]
#[path = "owner_names_tests.rs"]
mod owner_names_tests;

#[cfg(test)]
#[path = "pack_docs_tests.rs"]
mod pack_docs_tests;

#[cfg(test)]
#[path = "framework_docs_tests.rs"]
mod framework_docs_tests;

#[cfg(test)]
#[path = "reload_case_tests.rs"]
mod reload_case_tests;

#[cfg(test)]
#[path = "mark_tests.rs"]
mod mark_tests;
