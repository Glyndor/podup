//! The `x-podup-profile: hardened` baseline: the keys a service leaves out
//! are filled with a documented set of values, and the keys it writes are
//! left alone.
//!
//! The transform runs once, after every merge, so an explicit value in any
//! file wins over the profile and every consumer (`config`, `up`, `audit`
//! and the Quadlet export) reads the same effective values.

use crate::compose::types::service::X_PODUP_PROFILE;
use crate::compose::types::{ComposeFile, RestartPolicy, Service, StringOrList};
use crate::error::{ComposeError, Result};

/// The only profile there is.
const HARDENED: &str = "hardened";

/// The values the profile fills.
const CAP_DROP_ALL: &str = "ALL";
const MEMORY_LIMIT: &str = "512m";
const CPU_LIMIT: &str = "1";
const PIDS_LIMIT: i64 = 256;
const RESTART_ATTEMPTS: u32 = 3;
const NO_NEW_PRIVILEGES: &str = "no-new-privileges:true";
const TMPFS: &str = "/tmp:size=64m,nosuid,nodev";

/// Apply the profile to every service and every job of `file`.
///
/// Returns the first refusal: an unknown profile value, or a profiled
/// service that names no network or names the synthesized `default` one.
/// Both name `x-podup-profile`, and both happen before anything is created.
pub(crate) fn apply(file: &mut ComposeFile) -> Result<()> {
	for (name, service) in file.services.iter_mut() {
		apply_service(name, service, true)?;
	}
	for (name, job) in file.jobs.iter_mut() {
		// A job runs to completion. It is never restarted, so the profile
		// fills nothing that would restart it.
		apply_service(name, &mut job.service, false)?;
	}
	Ok(())
}

/// Apply the profile to one container.
///
/// `allow_restart` is false for a job: a job finishes once and is not
/// started again, so the profile must not give it a restart policy.
fn apply_service(name: &str, service: &mut Service, allow_restart: bool) -> Result<()> {
	let Some(profile) = service.profile.clone() else {
		return Ok(());
	};
	if profile != HARDENED {
		return Err(ComposeError::Invalid(format!(
			"service '{}': {X_PODUP_PROFILE} {profile:?} is not a known profile \
			 (expected one of: {HARDENED})",
			crate::error::sanitize_name(name)
		)));
	}
	require_named_networks(name, service)?;
	fill(service, allow_restart);
	Ok(())
}

/// Refuse a profiled service that does not name its networks, or that names
/// the synthesized `default` one.
///
/// The profile cannot invent a network: it does not know which networks the
/// project has, and a service left on `default` reaches the host the same
/// way it does today. `network_mode: none` is the one mode the profile
/// accepts: such a service reaches nothing, which is stricter than any named
/// network. Every other `network_mode:` names a network the file does not
/// declare, so it is refused.
fn require_named_networks(name: &str, service: &Service) -> Result<()> {
	if let Some(mode) = service.network_mode.as_deref() {
		if mode != "none" {
			return Err(ComposeError::Invalid(format!(
				"service '{}': {X_PODUP_PROFILE} '{HARDENED}' refuses network_mode: {mode:?}",
				crate::error::sanitize_name(name)
			)));
		}
		return Ok(());
	}
	let attached = service.networks.names();
	if attached.is_empty() {
		return Err(ComposeError::Invalid(format!(
			"service '{}': {X_PODUP_PROFILE} '{HARDENED}' requires named networks: the \
			 service declares none under 'networks:'; declare a network under the \
			 top-level 'networks:' key and list it under the service's 'networks:'",
			crate::error::sanitize_name(name)
		)));
	}
	if attached.iter().any(|net| net == "default") {
		return Err(ComposeError::Invalid(format!(
			"service '{}': {X_PODUP_PROFILE} '{HARDENED}' refuses the 'default' network: \
			 declare a named network under the top-level 'networks:' key and list it \
			 under the service's 'networks:'",
			crate::error::sanitize_name(name)
		)));
	}
	Ok(())
}

/// Fill the keys the service left out, and record each one it filled.
///
/// A key the operator wrote is never touched, including `false`, an empty
/// list and an unlimited value. The two list keys are the exception that
/// needs the raw presence: `cap_drop: []` and an absent `cap_drop` are both
/// an empty list, and the first one is a value the operator wrote.
fn fill(service: &mut Service, allow_restart: bool) {
	// A blank `mem_limit:` or `cpus:` is no value at all. It is cleared here so
	// that every check below, and the audit, read it as absent.
	if service
		.mem_limit
		.as_deref()
		.is_some_and(|t| t.trim().is_empty())
	{
		service.mem_limit = None;
	}
	if service.cpus.as_deref().is_some_and(|t| t.trim().is_empty()) {
		service.cpus = None;
	}
	if service.cap_drop.is_empty() && !service.declared("cap_drop") {
		service.cap_drop = vec![CAP_DROP_ALL.to_string()];
		record(service, "cap_drop", &format!("[{CAP_DROP_ALL}]"));
	}
	if !has_no_new_privileges(&service.security_opt)
		&& (!service.security_opt.is_empty() || !service.declared("security_opt"))
	{
		service.security_opt.push(NO_NEW_PRIVILEGES.to_string());
		record(
			service,
			"security_opt",
			&format!("[{}]", service.security_opt.join(", ")),
		);
	}
	if service.read_only.is_none() {
		service.read_only = Some(true);
		record(service, "read_only", "true");
	}
	if service.init.is_none() {
		service.init = Some(true);
		record(service, "init", "true");
	}
	if service.tmpfs.is_empty()
		&& !service.declared("tmpfs")
		&& !service.volumes.iter().any(|volume| {
			let target = volume.target().trim_end_matches('/');
			target == "/tmp"
		}) {
		service.tmpfs = StringOrList::Single(TMPFS.to_string());
		record(service, "tmpfs", TMPFS);
	}
	if service.pids_limit.is_none() && deploy_pids(service).is_none() {
		service.pids_limit = Some(PIDS_LIMIT);
		record(service, "pids_limit", &PIDS_LIMIT.to_string());
	}
	// Owned, because the fills below assign to the service this borrows from.
	let memory = effective_memory_text(service).map(str::to_owned);
	if service.mem_limit.is_none() && memory.is_none() {
		service.mem_limit = Some(MEMORY_LIMIT.to_string());
		record(service, "mem_limit", MEMORY_LIMIT);
	}
	if service.memswap_limit.is_none() {
		// The swap limit equals the memory limit: a service that may page
		// to disk does not hit its memory limit. When the operator set the
		// memory limit, the profile mirrors it; when the profile set it,
		// the two are the profile's own value.
		let swap = memory.unwrap_or_else(|| MEMORY_LIMIT.to_string());
		record(service, "memswap_limit", &swap);
		service.memswap_limit = Some(swap);
	}
	if !cpu_limit_in_effect(service) {
		service.cpus = Some(CPU_LIMIT.to_string());
		record(service, "cpus", CPU_LIMIT);
	}
	if allow_restart && service.restart.is_none() && deploy_restart(service).is_none() {
		service.restart = Some(RestartPolicy::OnFailure {
			max_attempts: Some(RESTART_ATTEMPTS),
		});
		record(service, "restart", "on-failure:3");
	}
}

/// Whether the list already carries a `no-new-privileges` entry, in either
/// spelling. The engine splits on `:` or `=` and the last entry wins
/// (`internal/backends/engine/workload/container/security.rs:64-94`), so an
/// entry the operator wrote is left alone.
fn has_no_new_privileges(options: &[String]) -> bool {
	options.iter().any(|option| {
		let key = option.split([':', '=']).next().unwrap_or(option);
		key.trim() == "no-new-privileges"
	})
}

/// The memory limit the container will run under, as it was written: the
/// top-level `mem_limit:`, else `deploy.resources.limits.memory:`.
fn effective_memory_text(service: &Service) -> Option<&str> {
	service
		.mem_limit
		.as_deref()
		.filter(|text| !text.trim().is_empty())
		.or_else(|| {
			service
				.deploy
				.as_ref()
				.and_then(|d| d.resources.as_ref())
				.and_then(|r| r.limits.as_ref())
				.and_then(|l| l.memory.as_deref())
				.filter(|text| !text.trim().is_empty())
		})
}

/// The PID limit under `deploy:`, when the file sets one there.
fn deploy_pids(service: &Service) -> Option<i64> {
	service
		.deploy
		.as_ref()
		.and_then(|d| d.resources.as_ref())
		.and_then(|r| r.limits.as_ref())
		.and_then(|l| l.pids)
}

/// Whether `deploy:` sets a restart policy, which the profile must not
/// override with its own.
fn deploy_restart(service: &Service) -> Option<&crate::compose::types::DeployConfig> {
	service
		.deploy
		.as_ref()
		.filter(|d| d.restart_policy.is_some())
}

/// Whether a CPU limit is in effect. The engine prefers `cpu_quota:` over
/// the quota derived from `cpus:` (`internal/backends/engine/workload/
/// container_config/resources.rs:67-72`), and the audit counts `cpuset:` as
/// a limit too (`internal/command_line/audit/check_runtime.rs:56-64`).
fn cpu_limit_in_effect(service: &Service) -> bool {
	service.cpu_quota.is_some()
		|| service
			.cpuset
			.as_deref()
			.is_some_and(|c| !c.trim().is_empty())
		|| service
			.deploy
			.as_ref()
			.and_then(|d| d.resources.as_ref())
			.and_then(|r| r.limits.as_ref())
			.and_then(|l| l.cpus.as_deref())
			.is_some_and(|c| !c.trim().is_empty())
		|| service
			.cpus
			.as_deref()
			.is_some_and(|c| !c.trim().is_empty())
}

/// Record that the profile filled `key` with `value`.
fn record(service: &mut Service, key: &str, value: &str) {
	service
		.profile_filled
		.push((key.to_string(), value.to_string()));
}

#[cfg(test)]
#[path = "profile_tests.rs"]
mod tests;
