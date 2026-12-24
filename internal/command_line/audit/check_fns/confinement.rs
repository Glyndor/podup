//! These are choices the audit reports and cannot judge without the host.

use podup::compose::types::{ComposeFile, Service};

use super::{finding, Finding};

/// Splits an entry the way the engine does (`parse_security_opts`): the key
/// ends at the first `:` or `=`, and neither side is trimmed. `unmask =ALL`
/// has the key `unmask ` and the engine ignores it, so the audit does too.
fn split_option(opt: &str) -> Option<(&str, &str)> {
	let i = opt.find([':', '='])?;
	Some((&opt[..i], &opt[i + 1..]))
}

/// Report named seccomp or AppArmor profiles; the host is needed to assess them.
pub fn check_custom_confinement_profile(
	name: &str,
	service: &Service,
	_file: &ComposeFile,
) -> Vec<Finding> {
	let mut out = Vec::new();
	for opt in &service.security_opt {
		let Some((key, value)) = split_option(opt) else {
			continue;
		};
		if !matches!(key, "seccomp" | "apparmor") || value.is_empty() || value == "unconfined" {
			continue;
		}
		out.push(finding(
			name,
			"custom_confinement_profile",
			&format!("security_opt: {opt} names a profile: reported, not assessed"),
		));
	}
	out
}

/// Report explicit SELinux label components without judging their host meaning.
pub fn check_custom_selinux_label(
	name: &str,
	service: &Service,
	_file: &ComposeFile,
) -> Vec<Finding> {
	let mut out = Vec::new();
	for opt in &service.security_opt {
		let Some((key, value)) = split_option(opt) else {
			continue;
		};
		if key != "label"
			|| !["user:", "role:", "type:", "level:", "filetype:"]
				.iter()
				.any(|prefix| value.strip_prefix(prefix).is_some_and(|v| !v.is_empty()))
		{
			continue;
		}
		out.push(finding(
			name,
			"custom_selinux_label",
			&format!("security_opt: {opt} is a custom SELinux label: reported, not assessed"),
		));
	}
	out
}

/// Report every non-empty path removed from the runtime's system path mask.
pub fn check_unmasked_system_paths(
	name: &str,
	service: &Service,
	_file: &ComposeFile,
) -> Vec<Finding> {
	let mut out = Vec::new();
	for opt in &service.security_opt {
		let Some((key, value)) = split_option(opt) else {
			continue;
		};
		if key != "unmask" || value.is_empty() {
			continue;
		}
		let what = if value.eq_ignore_ascii_case("ALL") {
			"every system path the runtime hides"
		} else {
			"a system path the runtime hides"
		};
		out.push(finding(
			name,
			"unmasked_system_paths",
			&format!("security_opt: {opt} shows the container {what}"),
		));
	}
	out
}

#[cfg(test)]
#[path = "tests/confinement_tests.rs"]
mod tests;
