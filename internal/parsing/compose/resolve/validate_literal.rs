//! The checks of `validate` that a file read with `--no-interpolate` runs too.
//! `validate` runs them on the interpolated file; `validate_config_uninterpolated`
//! runs them on the literal one. A value that holds a `${VAR}` placeholder is
//! left out of its check by itself, and every other value is judged as written.

use crate::compose::types::{
	ComposeFile, DependsOn, PortMapping, Service, ServiceNetworks, VolumeMount, VolumeType,
};
use crate::error::{ComposeError, Result};
use crate::parsing::compose::pre_start::declared_steps;
use crate::ports::parse_ports;

use super::holds_placeholder;
use super::port_holds_placeholder;
use super::validate_pod_networks::validate_pod_networks;

/// Where a container runs: a service, a job, or an init step of one of them.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
	Service,
	Job,
	Step,
}

/// The checks of every container of the file: the services, the jobs and their
/// init steps. `uninterpolated` is set for a file read with `--no-interpolate`.
pub(super) fn validate_literal(file: &ComposeFile, uninterpolated: bool) -> Result<()> {
	let pod = matches!(file.podman_pod(), Ok(true));
	let jobs = file.jobs.iter().map(|(name, job)| (name, &job.service));
	for (name, service) in file.services.iter().chain(jobs) {
		let role = if file.services.contains_key(name) {
			Role::Service
		} else {
			Role::Job
		};
		check_container(name, file, service, role, uninterpolated, pod)?;
		for (step_name, step) in declared_steps(name, service) {
			check_container(&step_name, file, step, Role::Step, uninterpolated, pod)?;
		}
	}
	for (name, service) in &file.services {
		validate_depends_on_defined(name, file, &judged(service, uninterpolated))?;
	}
	Ok(())
}

/// The checks of one container, as `role` runs it. `pod` is set for a project
/// that runs in x-podman-pod.
fn check_container(
	who: &str,
	file: &ComposeFile,
	container: &Service,
	role: Role,
	uninterpolated: bool,
	pod: bool,
) -> Result<()> {
	let judged = judged(container, uninterpolated);
	// A drive entry podup cannot run is refused while loading, before anything is
	// created, for a service, a job and an init step alike.
	super::drive::check_service_drives(who, file, &judged)?;
	validate_service_targets(who, file, &judged)?;
	validate_network_mode_networks(who, &judged)?;
	super::super::rules::memory::validate_memory_amounts(who, &judged)?;
	super::super::rules::cpus::validate_cpu_limits(who, &judged)?;
	super::super::rules::replicas::validate_replica_counts(who, &judged)?;
	if role != Role::Step {
		validate_volume_targets(who, &judged)?;
	}
	if pod {
		refuse_host_range(who, &judged.ports)?;
		if role != Role::Service {
			let kind = if role == Role::Job {
				"job"
			} else {
				"init step"
			};
			validate_pod_networks(who, &judged, kind)?;
		}
	}
	Ok(())
}

/// The copy of `service` that the checks judge. Uninterpolated, every value that
/// holds a placeholder is taken out of the copy, so its check leaves it alone;
/// the other values are kept as written.
fn judged(service: &Service, uninterpolated: bool) -> Service {
	let mut judged = service.clone();
	if !uninterpolated {
		return judged;
	}
	for text in [
		&mut judged.network_mode,
		&mut judged.pid,
		&mut judged.ipc,
		&mut judged.cpus,
		&mut judged.mem_limit,
		&mut judged.memswap_limit,
		&mut judged.mem_reservation,
		&mut judged.shm_size,
	] {
		clear_if_placeholder(text);
	}
	if let Some(resources) = judged
		.deploy
		.as_mut()
		.and_then(|deploy| deploy.resources.as_mut())
	{
		for spec in [resources.limits.as_mut(), resources.reservations.as_mut()]
			.into_iter()
			.flatten()
		{
			clear_if_placeholder(&mut spec.cpus);
			clear_if_placeholder(&mut spec.memory);
		}
	}
	judged.ports.retain(|port| !port_holds_placeholder(port));
	judged.volumes.retain(|mount| match mount {
		VolumeMount::Short(text) => !holds_placeholder(text),
		VolumeMount::Long { source, .. } => !source.as_deref().is_some_and(holds_placeholder),
	});
	match &mut judged.networks {
		ServiceNetworks::List(names) => names.retain(|name| !holds_placeholder(name)),
		ServiceNetworks::Map(map) => map.retain(|name, _| !holds_placeholder(name)),
		ServiceNetworks::Empty => {}
	}
	match &mut judged.depends_on {
		DependsOn::List(names) => names.retain(|name| !holds_placeholder(name)),
		DependsOn::Map(map) => map.retain(|name, _| !holds_placeholder(name)),
		DependsOn::Empty => {}
	}
	judged
}

/// Empty `text` when it holds a placeholder.
fn clear_if_placeholder(text: &mut Option<String>) {
	if text.as_deref().is_some_and(holds_placeholder) {
		*text = None;
	}
}

/// `service:<name>` in `network_mode`, `pid` or `ipc` joins that service's
/// container, so the service has to be in the file; a name defined nowhere is a
/// typo, not a container to look up.
fn validate_service_targets(name: &str, file: &ComposeFile, service: &Service) -> Result<()> {
	for (field, mode) in [
		("network_mode", &service.network_mode),
		("pid", &service.pid),
		("ipc", &service.ipc),
	] {
		let target = mode.as_deref().and_then(|m| m.strip_prefix("service:"));
		if let Some(target) = target.filter(|t| !file.services.contains_key(*t)) {
			return Err(ComposeError::Unsupported(format!(
				"service '{}': {field}: service:{} refers to a service the file does not \
				 define; define it, or name a container with `container:`",
				crate::error::sanitize_name(name),
				crate::error::sanitize_name(target)
			)));
		}
	}
	Ok(())
}

/// `network_mode` and `networks` cannot be combined: the live engine would honour
/// `network_mode` and drop the networks, and Quadlet would emit both.
fn validate_network_mode_networks(name: &str, service: &Service) -> Result<()> {
	if service.network_mode.is_some() && !service.networks.names().is_empty() {
		return Err(ComposeError::Unsupported(format!(
			"service '{}' sets both 'network_mode' and 'networks', which are \
			 mutually exclusive; keep one",
			crate::error::sanitize_name(name)
		)));
	}
	Ok(())
}

/// A short-form mount with an empty container path or an empty host path is
/// refused before anything is created, and so is a long-form volume whose source
/// is empty. Both usually come from an unset variable (`./data:${DEST}`,
/// `${DATA_DIR}:/var/lib/app`), and the engine's own error for them names
/// neither the service nor the mount. An empty host path would otherwise become
/// an anonymous volume.
fn validate_volume_targets(service: &str, svc: &Service) -> Result<()> {
	for (index, mount) in svc.volumes.iter().enumerate() {
		let Some((side, entry)) = empty_side(mount) else {
			continue;
		};
		let shown = crate::error::sanitize_name(&entry);
		return Err(ComposeError::Invalid(format!(
			"service '{}' has an empty {side} in services.{}.volumes[{index}] \
			 ('{shown}'); check that the variable it uses is set",
			crate::error::sanitize_name(service),
			crate::error::sanitize_name(service)
		)));
	}
	Ok(())
}

/// The side of a `volumes:` entry that is empty, with the entry as written. A
/// long-form mount has no single text, so it is named by its type and target.
fn empty_side(mount: &VolumeMount) -> Option<(&'static str, String)> {
	match mount {
		VolumeMount::Short(spec) => {
			let mut parts = spec.split(':');
			let source = parts.next().unwrap_or("");
			match parts.next() {
				Some("") => Some(("target", spec.clone())),
				Some(_) if source.is_empty() => Some(("source", spec.clone())),
				_ => None,
			}
		}
		VolumeMount::Long {
			volume_type: VolumeType::Volume,
			source: Some(source),
			target,
			..
		} if source.is_empty() => Some(("source", format!("type: volume, target: {target}"))),
		VolumeMount::Long {
			volume_type: VolumeType::Bind,
			source: Some(source),
			target,
			..
		} if source.is_empty() => Some(("source", format!("type: bind, target: {target}"))),
		_ => None,
	}
}

/// A host range on one container port is refused in a pod. The pod is created
/// once for all its services and publishes every port of such a range, where a
/// container outside a pod publishes one port of it.
fn refuse_host_range(who: &str, ports: &[PortMapping]) -> Result<()> {
	for mapping in ports {
		let Ok(parsed) = parse_ports(std::slice::from_ref(mapping)) else {
			continue;
		};
		if parsed.iter().all(|p| p.host_range.is_none()) {
			continue;
		}
		let entry = match mapping {
			PortMapping::Short(text) => crate::error::sanitize_name(text).into_owned(),
			PortMapping::Long { .. } => "the long form".to_string(),
		};
		return Err(ComposeError::Invalid(format!(
			"service '{}' publishes the host range of '{entry}' on one container port, \
			 which x-podman-pod cannot honour: a pod publishes every port of the range; \
			 list one host port, or drop x-podman-pod",
			crate::error::sanitize_name(who)
		)));
	}
	Ok(())
}

/// Every service a service `depends_on` must be defined in the file, whether the
/// dependency is required or not. Docker Compose refuses the project when it is
/// not (`service "app" depends on undefined service "nope": invalid compose
/// project`), and a name that is defined nowhere cannot be "not available": it is
/// a typo, which `required: false` would otherwise hide. A service that is defined
/// but left out of the run by an inactive profile is defined, and is not touched
/// here. (A service cannot depend on a job: that is refused when the file is read.)
fn validate_depends_on_defined(name: &str, file: &ComposeFile, service: &Service) -> Result<()> {
	for dep in service.depends_on.service_names() {
		if !file.services.contains_key(&dep) {
			return Err(ComposeError::Invalid(format!(
				"service '{}' depends on undefined service '{}'; define it, or remove \
				 it from 'depends_on'",
				crate::error::sanitize_name(name),
				crate::error::sanitize_name(&dep)
			)));
		}
	}
	Ok(())
}

#[cfg(test)]
#[path = "validate_literal_tests.rs"]
mod tests;
