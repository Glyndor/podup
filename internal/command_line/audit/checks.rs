//! Hardening checks: registry of every check the audit carries, plus the
//! [`run_checks`] dispatch that walks it. `CHECK_REGISTRY` is the single source
//! of truth: `audit --list-checks` iterates it to print ids and descriptions,
//! and `audit_file` iterates the same to invoke each `run` function. A check
//! function in `check_fns` constructs its findings with a hand-written
//! `&'static str` for `id`; a unit test in `audit_tests.rs` pins the
//! equivalence, so the listing and the run cannot drift: an id the listing
//! promises is one a finding can emit, and an id a finding emits is one the
//! listing can name.
//!
//! Every check id is a stable snake_case string. Renaming one is a breaking
//! change for consumers; add new ids instead. Adding a check is one entry in
//! the registry plus one function in `check_fns`.
//!
//! Every entry also carries the [`Severity`] of the findings it raises. The
//! registry is the only place that assigns it: `run_checks` copies it onto
//! every finding, so the check function holds no copy of its own and the
//! listing, the JSON output and the table cannot disagree about it.

use std::path::Path;

use podup::compose::types::{ComposeFile, Service};

use super::Finding;

#[path = "check_fns/mod.rs"]
mod check_fns;

#[path = "check_sensitive_bind.rs"]
mod check_sensitive_bind;

#[path = "check_runtime.rs"]
mod check_runtime;

pub(super) use check_sensitive_bind::check_sensitive_bind_mount;

pub(super) use check_fns::{
	check_bind_outside_project, check_custom_confinement_profile, check_custom_dns,
	check_custom_selinux_label, check_dangerous_capability, check_default_network,
	check_dev_script_unknown, check_dev_server_on_loopback, check_dev_server_published,
	check_device_cgroup_rule, check_external_network_unknown,
	check_framework_without_ingress_filter, check_host_device, check_host_namespace,
	check_mount_missing_hardening, check_network_not_internal, check_nextjs_without_ingress_filter,
	check_no_cap_drop_all, check_no_memory_limit, check_no_new_privileges_off, check_no_pids_limit,
	check_no_userns, check_oom_kill_disable, check_port_published_on_all_interfaces,
	check_port_published_on_wildcard, check_private_port_published, check_privileged,
	check_profile_no_healthcheck, check_profile_no_user, check_secret_in_environment,
	check_sensitive_host_source, check_sysctl_override, check_telemetry_enabled,
	check_tmpfs_unbounded, check_ulimit_unbounded, check_unconfined_security_opt,
	check_undeclared_outbound, check_unmasked_system_paths, check_unpinned_image,
	check_writable_root,
};

pub(super) use check_runtime::{
	check_no_cpu_limit, check_no_health_action, check_no_init, check_no_restart_policy,
	check_swap_unbounded,
};

// `segments` is a helper only consumed from `check_fns` itself during the
// build and from `check_fns/secrets_tests.rs` via `crate::segments` under
// `cfg(test)`. Re-export it under the same gate so the non-test build stays
// warning-clean: any drift in the helper still hits the test path that has
// always read it through this module.
#[cfg(test)]
pub(super) use check_fns::segments;
#[cfg(test)]
pub(super) use check_fns::PRIVATE_VALUE_PREFIXES;

/// Every check has the same shape: take the service name and the parsed
/// service plus the whole file (for cross-service context), return the
/// findings the service raises under this check. Pinned here so the
/// `CHECK_REGISTRY` stays trivial and a new check is one entry plus one
/// function.
type CheckFn = fn(&str, &Service, &ComposeFile) -> Vec<Finding>;

/// What a check that resolves host paths needs beyond the container the
/// other checks read: the project directory relative paths resolve against,
/// and the container as the compose file wrote it. The audit reads env files
/// and anchors relative bind sources before the checks run, which erases
/// both the `env_file:` entries and the difference between a relative and
/// an absolute source.
pub(super) struct HostContext<'a> {
	/// The whole compose file, for the top-level `secrets:` and `configs:`.
	pub file: &'a ComposeFile,
	/// The container before its env files were read and its binds anchored.
	pub written: &'a Service,
	/// The project directory, absolute.
	pub base_dir: &'a Path,
	/// The file as written, before the active profiles removed its services.
	pub declared: &'a ComposeFile,
}

/// A check that judges host paths: the container name and its context.
type HostCheckFn = fn(&str, &HostContext<'_>) -> Vec<Finding>;

/// A check that needs the file as written as well as the narrowed one: the
/// container name, the container, the narrowed file and the file as written.
type DeclaredCheckFn = fn(&str, &Service, &ComposeFile, &ComposeFile) -> Vec<Finding>;

/// How a registry entry runs: on the container alone, or with the host
/// context. Two shapes so the checks that never touch a host path keep the
/// signature their tests call directly.
pub(super) enum CheckRun {
	/// Reads the prepared container and the file.
	Service(CheckFn),
	/// Reads the written container, the file and the project directory.
	Host(HostCheckFn),
	/// Reads the prepared container, the file and the file as written.
	Declared(DeclaredCheckFn),
}

/// How serious a finding is. Ordered from lowest to highest, so the worst
/// severity of a set of findings is their maximum and the audit table can
/// roll a service's findings up into one word.
///
/// The severity belongs to the check, not to the finding: the registry
/// carries it and `run_checks` copies it onto every finding the check
/// produces, so the listing, the JSON and the table all read the same value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, clap::ValueEnum)]
pub enum Severity {
	/// A gap that costs little on its own: a missing lifecycle policy, a
	/// missing resource limit.
	Low,
	/// A gap that weakens the container without handing it the host: a
	/// writable root filesystem, an image that is not pinned.
	Medium,
	/// A gap that exposes the host or a secret to the container: a port on
	/// every interface, a secret in the environment.
	High,
	/// A gap that removes a boundary outright: the container is the host.
	Critical,
}

impl Severity {
	/// The lowercase name the JSON output and the table print. The same
	/// word in both, so a consumer reading either surface reads one scale.
	pub fn as_str(self) -> &'static str {
		match self {
			Severity::Low => "low",
			Severity::Medium => "medium",
			Severity::High => "high",
			Severity::Critical => "critical",
		}
	}
}

/// One entry in [`CHECK_REGISTRY`]: the stable check id, its one-line
/// description for `audit --list-checks`, and the run function that emits
/// findings carrying that id. Carried together so the listing path and the
/// audit dispatch path cannot drift; if a check function changes its emitted
/// id, a unit test fails before the registry reaches the binary.
pub(super) struct CheckDescriptor {
	/// Stable snake_case id the run function emits and the listing prints.
	pub id: &'static str,
	/// One-line description printed by `audit --list-checks` (table and JSON).
	/// Plain prose, no markup; the field is what shows when an integrator
	/// diffs the listing between releases.
	pub description: &'static str,
	/// The run function called by `run_checks` for one service.
	pub run: CheckRun,
	/// The flag that enables this check, when it is opt-in. `None`
	/// means the check runs every time `audit` walks a compose file.
	/// The flag string is what `audit --list-checks` prints in the
	/// `opt_in` field (`#1881`), so an integrator can see the toggle
	/// exists without reading the source.
	pub opt_in: Option<&'static str>,
	/// How serious a finding of this check is. The registry is the only
	/// place that assigns it: `run_checks` copies it onto every finding
	/// the check produces, so no check function carries a copy of its own
	/// and the listing cannot disagree with the report.
	pub severity: Severity,
}

/// Apply every registered check to one service, returning the union of all
/// findings. Iterates [`CHECK_REGISTRY`] so the listing path and the audit
/// dispatch path always enumerate the same set of checks: a check listed by
/// `audit --list-checks` is one the audit path will run, and vice versa.
///
/// `service_name` is the compose key; it is folded into each finding so the
/// renderer can group by service.
///
/// `opt_in` is the slice of opt-in flag names the caller has enabled on
/// this run (e.g. `&["--wildcard-binds"]`). A registry entry whose
/// `opt_in` is `Some(flag)` only fires when `flag` is in the slice;
/// `None` always fires. Passing `&[]` runs every always-on check and
/// skips every opt-in one, which is what `audit` does without flags.
///
/// Every finding leaves here carrying the severity of the registry entry
/// that raised it, so no check function holds a copy of its own and the
/// report and the listing read one scale.
pub(super) fn run_checks(
	service_name: &str,
	service: &Service,
	host: &HostContext<'_>,
	opt_in: &[&'static str],
) -> Vec<Finding> {
	let mut out = Vec::new();
	for check in CHECK_REGISTRY {
		if let Some(flag) = check.opt_in {
			if !opt_in.contains(&flag) {
				continue;
			}
		}
		let mut findings = match check.run {
			CheckRun::Service(run) => run(service_name, service, host.file),
			CheckRun::Host(run) => run(service_name, host),
			CheckRun::Declared(run) => run(service_name, service, host.file, host.declared),
		};
		// The severity comes from the registry entry, never from the check
		// function: one place assigns it, so the listing, the JSON and the
		// table cannot disagree about how serious a finding is.
		for finding in &mut findings {
			finding.severity = check.severity;
		}
		out.extend(findings);
	}
	out
}

/// Every check the audit carries. Single source of truth: `audit --list-checks`
/// iterates this to print ids+descriptions; `run_checks` iterates the same to
/// invoke each `run` function. Adding a check is one entry plus one function.
///
/// Each `id` here must match the `Finding.check` the corresponding `run`
/// function emits; the drift test in `audit_tests.rs` pins this without
/// coupling to the listing renderer, so a hand-edited id that goes one way
/// and not the other flips the test before the binary carries the lie.
pub(super) const CHECK_REGISTRY: &[CheckDescriptor] = &[
	CheckDescriptor {
		id: "privileged",
		description: "privileged: true grants extended host privileges.",
		run: CheckRun::Service(check_privileged),
		opt_in: None,
		severity: Severity::Critical,
	},
	CheckDescriptor {
		id: "host_namespace",
		description: "a host-binding namespace mode shares the host's or another container's namespace.",
		run: CheckRun::Service(check_host_namespace),
		opt_in: None,
		severity: Severity::Critical,
	},
	CheckDescriptor {
		id: "dangerous_capability",
		description: "cap_add carries a capability from the dangerous list (kernel admin, audit, networking, device nodes).",
		run: CheckRun::Service(check_dangerous_capability),
		opt_in: None,
		severity: Severity::Critical,
	},
	CheckDescriptor {
		id: "writable_root",
		description: "read_only is not true: the container's root filesystem is writable.",
		run: CheckRun::Service(check_writable_root),
		opt_in: None,
		severity: Severity::Medium,
	},
	CheckDescriptor {
		id: "no_cap_drop_all",
		description: "cap_drop does not contain ALL: the service keeps the runtime's default capability set.",
		run: CheckRun::Service(check_no_cap_drop_all),
		opt_in: None,
		severity: Severity::High,
	},
	CheckDescriptor {
		id: "no_new_privileges_off",
		description: "security_opt is missing no-new-privileges:true: setuid binaries may regain privileges.",
		run: CheckRun::Service(check_no_new_privileges_off),
		opt_in: None,
		severity: Severity::High,
	},
	CheckDescriptor {
		id: "no_pids_limit",
		description: "pids_limit is not set: a fork bomb can exhaust the host's process table.",
		run: CheckRun::Service(check_no_pids_limit),
		opt_in: None,
		severity: Severity::Medium,
	},
	CheckDescriptor {
		id: "no_memory_limit",
		description: "neither mem_limit nor deploy.resources.limits.memory is parseable: a leak can OOM the host.",
		run: CheckRun::Service(check_no_memory_limit),
		opt_in: None,
		severity: Severity::Medium,
	},
	CheckDescriptor {
		id: "oom_kill_disable",
		description: "oom_kill_disable keeps the kernel from killing a container that ran out of memory",
		run: CheckRun::Service(check_oom_kill_disable),
		opt_in: None,
		severity: Severity::Medium,
	},
	CheckDescriptor {
		id: "no_userns",
		description: "userns_mode is not set: rootless Podman's default maps container root to your host user; set `auto` explicitly for a private subordinate UID range.",
		run: CheckRun::Service(check_no_userns),
		opt_in: None,
		severity: Severity::High,
	},
	CheckDescriptor {
		id: "secret_in_environment",
		description: "an environment variable name contains a secret-bearing segment (PASSWORD, SECRET, TOKEN, KEY) and a value is set in compose; the few names and values that hold no secret are listed in docs/commands-reference.md; move it to secrets:.",
		run: CheckRun::Service(check_secret_in_environment),
		opt_in: None,
		severity: Severity::High,
	},
	CheckDescriptor {
		id: "port_published_on_all_interfaces",
		description: "a port is published without a host IP, so the bind falls on every host interface.",
		run: CheckRun::Service(check_port_published_on_all_interfaces),
		opt_in: None,
		severity: Severity::High,
	},
	CheckDescriptor {
		id: "sensitive_bind_mount",
		description: "a bind mount exposes a sensitive host path: a container runtime socket, or /proc, /sys, /dev, /etc, /boot, /root or a runtime directory holding a socket.",
		run: CheckRun::Service(check_sensitive_bind_mount),
		opt_in: None,
		severity: Severity::Critical,
	},
	CheckDescriptor {
		id: "unpinned_image",
		description: "image has no tag (defaults to :latest), pins to :latest, or is not anchored by a digest.",
		run: CheckRun::Service(check_unpinned_image),
		opt_in: None,
		severity: Severity::Medium,
	},
	CheckDescriptor {
		id: "port_published_on_wildcard",
		description: "a port is published with an explicit wildcard host IP (0.0.0.0 or ::); off by default, enable with --wildcard-binds.",
		run: CheckRun::Service(check_port_published_on_wildcard),
		opt_in: Some("--wildcard-binds"),
		severity: Severity::High,
	},
	CheckDescriptor {
		id: "private_port_published",
		description: "a port a service declares private in x-podup-private-ports is published on the host, on any address; a shared network namespace is reported as unresolved, never as private; an entry the port parser cannot read is reported, never skipped.",
		run: CheckRun::Declared(check_private_port_published),
		opt_in: None,
		severity: Severity::High,
	},
	CheckDescriptor {
		id: "dev_server_published",
		description: "a development server is published on the host",
		run: CheckRun::Service(check_dev_server_published),
		opt_in: None,
		severity: Severity::High,
	},
	CheckDescriptor {
		id: "dev_server_on_loopback",
		description: "a development server is published on loopback",
		run: CheckRun::Service(check_dev_server_on_loopback),
		opt_in: None,
		severity: Severity::Low,
	},
	CheckDescriptor {
		id: "dev_script_unknown",
		description: "a package script named like a development server is published on the host, and its content is not visible",
		run: CheckRun::Service(check_dev_script_unknown),
		opt_in: None,
		severity: Severity::Low,
	},
	CheckDescriptor {
		id: "nextjs_without_ingress_filter",
		description: "a Next.js server is published on the host with no ingress filter of the nextjs pack; informational, and silent when the nextjs pack is declared",
		run: CheckRun::Host(check_nextjs_without_ingress_filter),
		opt_in: None,
		severity: Severity::Low,
	},
	CheckDescriptor {
		id: "framework_without_ingress_filter",
		description: "a service that serves Django, Laravel, WordPress or PHP on a published port with no ingress filter in front of it",
		run: CheckRun::Host(check_framework_without_ingress_filter),
		opt_in: None,
		severity: Severity::Low,
	},
	CheckDescriptor {
		id: "telemetry_enabled",
		description: "a service whose image or build is known to report usage to its maker, with nothing that turns it off",
		run: CheckRun::Host(check_telemetry_enabled),
		opt_in: None,
		severity: Severity::Low,
	},
	CheckDescriptor {
		id: "default_network",
		description: "a service joins the default network (no network named, or default); off by default, enable with --default-network.",
		run: CheckRun::Service(check_default_network),
		opt_in: Some("--default-network"),
		severity: Severity::Low,
	},
	CheckDescriptor {
		id: "network_not_internal",
		description: "a service is attached to a network that is not internal (no internal setting, or internal false), or sets a network_mode other than none, host, service:* or container:*; off by default, enable with --network-not-internal.",
		run: CheckRun::Service(check_network_not_internal),
		opt_in: Some("--network-not-internal"),
		severity: Severity::Medium,
	},
	CheckDescriptor {
		id: "external_network_unknown",
		description: "a service is attached to an external network whose definition is not in the compose file; off by default, enable with --external-network-unknown.",
		run: CheckRun::Service(check_external_network_unknown),
		opt_in: Some("--external-network-unknown"),
		severity: Severity::Low,
	},
	CheckDescriptor {
		id: "undeclared_outbound",
		description: "a service that declares no x-podup-egress may reach beyond the project through a non-internal network, the host namespace or a shared namespace; an external network or an unresolvable shared namespace is reported as unknown; off by default, enable with --undeclared-outbound.",
		run: CheckRun::Service(check_undeclared_outbound),
		opt_in: Some("--undeclared-outbound"),
		severity: Severity::Medium,
	},
	CheckDescriptor {
		id: "no_restart_policy",
		description: "neither restart nor deploy.restart_policy is set: a process that exits stays exited until someone redeploys.",
		run: CheckRun::Service(check_no_restart_policy),
		opt_in: None,
		severity: Severity::Low,
	},
	CheckDescriptor {
		id: "no_init",
		description: "init is not true: PID 1 is the app, orphans become zombies and SIGTERM may wait out the whole stop timeout.",
		run: CheckRun::Service(check_no_init),
		opt_in: None,
		severity: Severity::Low,
	},
	CheckDescriptor {
		id: "no_health_action",
		description: "a non-disabled healthcheck has no x-podman-on-failure: an unhealthy container stays unhealthy and nothing acts on it.",
		run: CheckRun::Service(check_no_health_action),
		opt_in: None,
		severity: Severity::Low,
	},
	CheckDescriptor {
		id: "swap_unbounded",
		description: "a memory limit is in effect but memswap_limit is absent, is -1, or differs from the memory limit: the service can page to disk instead of hitting its memory limit.",
		run: CheckRun::Service(check_swap_unbounded),
		opt_in: None,
		severity: Severity::Medium,
	},
	CheckDescriptor {
		id: "no_cpu_limit",
		description: "neither cpus nor deploy.resources.limits.cpus nor cpu_quota gives a limit: one service can take every core of the host.",
		run: CheckRun::Service(check_no_cpu_limit),
		opt_in: None,
		severity: Severity::Low,
	},
	CheckDescriptor {
		id: "host_device",
		description: "devices: passes a host device into the container.",
		run: CheckRun::Service(check_host_device),
		opt_in: None,
		severity: Severity::Critical,
	},
	CheckDescriptor {
		id: "unconfined_security_opt",
		description: "security_opt turns off a confinement layer: the seccomp or the AppArmor profile, or the SELinux label separation.",
		run: CheckRun::Service(check_unconfined_security_opt),
		opt_in: None,
		severity: Severity::Critical,
	},
	CheckDescriptor {
		id: "device_cgroup_rule",
		description: "device_cgroup_rules: lets the container use host device nodes beyond the default set.",
		run: CheckRun::Service(check_device_cgroup_rule),
		opt_in: None,
		severity: Severity::Critical,
	},
	CheckDescriptor {
		id: "sensitive_host_source",
		description: "a secret or config file, env_file, build context, Dockerfile or additional build context names a sensitive host path, such as a credentials directory in the home or the home itself.",
		run: CheckRun::Host(check_sensitive_host_source),
		opt_in: None,
		severity: Severity::High,
	},
	CheckDescriptor {
		id: "bind_outside_project",
		description: "a relative or ~ bind source resolves outside the project directory, directly or through a symbolic link.",
		run: CheckRun::Host(check_bind_outside_project),
		opt_in: None,
		severity: Severity::High,
	},
	CheckDescriptor {
		id: "tmpfs_unbounded",
		description: "a tmpfs mount has no size limit; off by default, enable with --extended-hardening",
		run: CheckRun::Service(check_tmpfs_unbounded),
		opt_in: Some("--extended-hardening"),
		severity: Severity::Medium,
	},
	CheckDescriptor {
		id: "mount_missing_hardening",
		description: "a writable mount lacks noexec, nosuid or nodev; off by default, enable with --extended-hardening",
		run: CheckRun::Service(check_mount_missing_hardening),
		opt_in: Some("--extended-hardening"),
		severity: Severity::Low,
	},
	CheckDescriptor {
		id: "custom_confinement_profile",
		description: "a custom seccomp or AppArmor profile is configured; off by default, enable with --extended-hardening",
		run: CheckRun::Service(check_custom_confinement_profile),
		opt_in: Some("--extended-hardening"),
		severity: Severity::Low,
	},
	CheckDescriptor {
		id: "custom_selinux_label",
		description: "a custom SELinux label is configured; off by default, enable with --extended-hardening",
		run: CheckRun::Service(check_custom_selinux_label),
		opt_in: Some("--extended-hardening"),
		severity: Severity::Medium,
	},
	CheckDescriptor {
		id: "unmasked_system_paths",
		description: "a system path is unmasked in the container; off by default, enable with --extended-hardening",
		run: CheckRun::Service(check_unmasked_system_paths),
		opt_in: Some("--extended-hardening"),
		severity: Severity::High,
	},
	CheckDescriptor {
		id: "custom_dns",
		description: "custom DNS settings are configured; off by default, enable with --extended-hardening",
		run: CheckRun::Service(check_custom_dns),
		opt_in: Some("--extended-hardening"),
		severity: Severity::Low,
	},
	CheckDescriptor {
		id: "sysctl_override",
		description: "custom sysctl values are configured; off by default, enable with --extended-hardening",
		run: CheckRun::Service(check_sysctl_override),
		opt_in: Some("--extended-hardening"),
		severity: Severity::Low,
	},
	CheckDescriptor {
		id: "ulimit_unbounded",
		description: "an ulimit is set to unlimited (-1); off by default, enable with --extended-hardening",
		run: CheckRun::Service(check_ulimit_unbounded),
		opt_in: Some("--extended-hardening"),
		severity: Severity::Low,
	},
	CheckDescriptor {
		id: "profile_no_user",
		description: "the service is in the hardened profile but declares no user: the process runs as the image's user, which is root in most images.",
		run: CheckRun::Service(check_profile_no_user),
		opt_in: None,
		severity: Severity::Medium,
	},
	CheckDescriptor {
		id: "profile_no_healthcheck",
		description: "the service is in the hardened profile but declares no healthcheck: nothing detects a container that stopped serving.",
		run: CheckRun::Service(check_profile_no_healthcheck),
		opt_in: None,
		severity: Severity::Low,
	},
];

#[cfg(test)]
mod more_tests;
#[cfg(test)]
#[path = "check_runtime_cpu_tests.rs"]
mod runtime_cpu_tests;
#[cfg(test)]
#[path = "check_runtime_health_tests.rs"]
mod runtime_health_tests;
#[cfg(test)]
#[path = "check_runtime_swap_tests.rs"]
mod runtime_swap_tests;
#[cfg(test)]
#[path = "check_runtime_tests.rs"]
mod runtime_tests;
#[cfg(test)]
#[path = "checks_tests.rs"]
mod tests;
