//! The per-check run functions: one pure function per audit check id, each
//! returning the findings a service raises under that check. Empty list =
//! passed. Split out of `checks.rs` so the registry (which enumerates them
//! for `audit --list-checks`) and the function bodies stay readable on their
//! own; a new check still adds one entry to the registry plus one function
//! here. The drift test in `audit_tests.rs` pins the registry id against the
//! `&'static str` each function passes to `finding`, so a change that updates
//! one side and not the other cannot land.

use super::{Finding, Severity};

mod confinement;
mod dev_server;
mod frameworks;
mod host_escape;
mod image;
mod limits;
mod mounts;
mod namespaces;
mod network;
mod nextjs;
mod overrides;
mod package_json;
mod ports;
mod private_ports;
mod privileges;
mod profile;
mod root_filesystem;
mod secrets;
mod telemetry;
mod telemetry_table;

pub use confinement::{
	check_custom_confinement_profile, check_custom_selinux_label, check_unmasked_system_paths,
};
pub use dev_server::{
	check_dev_script_unknown, check_dev_server_on_loopback, check_dev_server_published,
};
pub use frameworks::check_framework_without_ingress_filter;
pub use host_escape::{
	check_bind_outside_project, check_device_cgroup_rule, check_host_device,
	check_sensitive_host_source, check_unconfined_security_opt,
};
pub use image::check_unpinned_image;
pub use limits::{check_no_memory_limit, check_no_pids_limit, check_oom_kill_disable};
pub use mounts::{check_mount_missing_hardening, check_tmpfs_unbounded};
pub use namespaces::{check_host_namespace, check_no_userns};
pub use network::{
	check_default_network, check_external_network_unknown, check_network_not_internal,
	check_undeclared_outbound,
};
pub use nextjs::check_nextjs_without_ingress_filter;
pub use overrides::{check_custom_dns, check_sysctl_override, check_ulimit_unbounded};
pub use ports::{check_port_published_on_all_interfaces, check_port_published_on_wildcard};
pub use private_ports::check_private_port_published;
pub use privileges::{
	check_dangerous_capability, check_no_cap_drop_all, check_no_new_privileges_off,
	check_privileged,
};
pub use profile::{check_profile_no_healthcheck, check_profile_no_user};
pub use root_filesystem::check_writable_root;
#[cfg(test)]
pub use secrets::PRIVATE_VALUE_PREFIXES;
pub use secrets::{check_secret_in_environment, segments};
pub use telemetry::check_telemetry_enabled;

/// Construct one [`Finding`]. Private to this module so callers always go
/// through `run_checks`, and so the field-name ordering (service, check,
/// reason) is consistent across all checks.
///
/// The severity starts at [`Severity::Low`]: the check function does not know
/// how serious its own check is, and `run_checks` overwrites the value with
/// the one the registry holds for the check that raised the finding.
pub(super) fn finding(name: &str, check: &'static str, reason: &str) -> Finding {
	Finding {
		service: name.to_string(),
		check,
		reason: reason.to_string(),
		severity: Severity::Low,
	}
}

#[cfg(test)]
#[path = "tests/secrets_tests.rs"]
mod secrets_tests;

#[cfg(test)]
#[path = "tests/image_tests.rs"]
mod image_tests;

#[cfg(test)]
mod ports_tests;

#[cfg(test)]
mod ports_wildcard_tests;

#[cfg(test)]
#[path = "tests/private_ports_tests.rs"]
mod private_ports_tests;

#[cfg(test)]
#[path = "tests/network_tests.rs"]
mod network_tests;

#[cfg(test)]
#[path = "tests/undeclared_outbound_tests.rs"]
mod undeclared_outbound_tests;

#[cfg(test)]
#[path = "tests/privileges_tests.rs"]
mod privileges_tests;

#[cfg(test)]
#[path = "tests/namespaces_tests.rs"]
mod namespaces_tests;

#[cfg(test)]
#[path = "tests/root_filesystem_tests.rs"]
mod root_filesystem_tests;

#[cfg(test)]
#[path = "tests/limits_tests.rs"]
mod limits_tests;

#[cfg(test)]
#[path = "tests/mounts_tests.rs"]
mod mounts_tests;

#[cfg(test)]
#[path = "tests/overrides_tests.rs"]
mod overrides_tests;
