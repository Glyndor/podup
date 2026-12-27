//! Whether a restart policy starts a container again after it stopped. Shared
//! by the attach and the logs follow, which read the same inspect.

/// Whether the restart policy `policy` starts a container that stopped with
/// `exit_code` again. `always` and `unless-stopped` always do; `on-failure` only
/// after a non-zero exit; any other policy, or none, never does.
pub(super) fn policy_restarts(policy: Option<&str>, exit_code: Option<i64>) -> bool {
	match policy {
		Some("always" | "unless-stopped") => true,
		Some("on-failure") => exit_code.unwrap_or(0) != 0,
		_ => false,
	}
}

#[cfg(test)]
#[path = "restart_tests.rs"]
mod tests;
