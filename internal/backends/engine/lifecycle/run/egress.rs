//! A one-off container of a service that declares `x-podup-egress`. It has
//! the service's networks and proxy variables, so it reaches the destinations
//! through the service's proxy, and it has no route of its own: the proxy is
//! its only way out. The proxy is started with the one-off as a dependency
//! of the service. `run --no-deps` would start the one-off without it, so that
//! combination is refused instead of failing later with a name that does not
//! resolve.

use std::collections::HashSet;

use crate::compose::types::ComposeFile;
use crate::error::{ComposeError, Result};

/// Refuse `run --no-deps` for a service that declares `x-podup-egress`.
pub(super) fn refuse_without_proxy(
	file: &ComposeFile,
	service_name: &str,
	no_deps: bool,
) -> Result<()> {
	let Some(service) = file.services.get(service_name) else {
		return Ok(());
	};
	if !no_deps || service.egress.is_none() {
		return Ok(());
	}
	Err(ComposeError::Unsupported(format!(
		"service '{}' declares x-podup-egress, and its one-off container reaches the network \
		 through its egress proxy, which --no-deps does not start; run it without --no-deps",
		crate::error::sanitize_name(service_name)
	)))
}

/// The services whose `tcp:` names a run resolves before it starts anything: the
/// one-off's own service, and the owner of a generated proxy the one-off is.
///
/// The dependencies' `up` resolves only the services it starts, and the one-off's
/// own service is not one of them. A `tcp:` name becomes a rule of the proxy's
/// rules file only once its addresses are known, and the proxy refuses a
/// destination it has no rule for.
pub(super) fn resolution_scope(file: &ComposeFile, service_name: &str) -> HashSet<String> {
	let mut scope = HashSet::new();
	let Some(service) = file.services.get(service_name) else {
		return scope;
	};
	if service.egress.is_some() {
		scope.insert(service_name.to_string());
	}
	if let Some(owner) = service
		.unknown
		.get(crate::compose::egress::MARK)
		.and_then(serde_yaml::Value::as_str)
	{
		scope.insert(owner.to_string());
	}
	// The owner of a generated proxy whose rules config the one-off's service
	// mounts: the one-off's container reads that file, so its names are resolved
	// too, or the upload would put an unresolved template where the resolved
	// rules belong.
	let mounted = mounted_configs(service);
	for proxy in file.services.values() {
		let Some(owner) = proxy
			.unknown
			.get(crate::compose::egress::MARK)
			.and_then(serde_yaml::Value::as_str)
		else {
			continue;
		};
		if proxy
			.configs
			.iter()
			.any(|config| mounted.iter().any(|name| name == config.source()))
		{
			scope.insert(owner.to_string());
		}
	}
	scope
}

/// The config sources the one-off's containers mount: the service's own, and those
/// its init steps add. A step inherits the service's configs and may declare more of
/// its own; each one is a config the step's create names.
fn mounted_configs(service: &crate::compose::types::Service) -> Vec<String> {
	let mut names: Vec<String> = service
		.configs
		.iter()
		.map(|config| config.source().to_string())
		.collect();
	for step in crate::compose::pre_start::build_steps(service) {
		for config in &step.configs {
			names.push(config.source().to_string());
		}
	}
	names
}

/// The file with the addresses of the run's `tcp:` names resolved. It is resolved
/// by the resolver `up` uses, with the same bound and deadline, so a name that does
/// not resolve stops the run with the same error text.
pub(super) async fn resolved_for_run(
	file: &ComposeFile,
	service_name: &str,
) -> Result<ComposeFile> {
	let scope = resolution_scope(file, service_name);
	let mut resolved = file.clone();
	if !scope.is_empty() {
		crate::compose::resolve_egress_targets_for(&mut resolved, &scope).await?;
	}
	Ok(resolved)
}

/// The file as the one-off uploads its project secrets from. The generated
/// configs are left out, so a template does not replace the rules the dependencies'
/// `up` wrote, except the configs the one-off's own service mounts: those are
/// always kept, so the create finds the secret it names. `up` writes the unresolved
/// template for an owner outside the resolution scope; that predates this function
/// and is not changed here.
pub(super) fn without_generated_configs(file: &ComposeFile, service_name: &str) -> ComposeFile {
	let mut upload = file.clone();
	let own: Vec<String> = file
		.services
		.get(service_name)
		.map(mounted_configs)
		.unwrap_or_default();
	let generated: Vec<String> = file
		.services
		.values()
		.filter(|svc| svc.unknown.contains_key(crate::compose::egress::MARK))
		.flat_map(|svc| svc.configs.iter().map(|config| config.source().to_string()))
		.collect();
	for name in generated {
		if !own.contains(&name) {
			upload.configs.shift_remove(&name);
		}
	}
	upload
}

#[cfg(test)]
#[path = "egress_tests.rs"]
mod tests;
