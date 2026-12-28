//! The calls a test records from a fake `systemctl` or `loginctl`, split into the
//! ones that change the unit manager and the read-only ones.
//!
//! Every integration test file is its own crate, so a test declares this with
//! `#[path = "../../hostile/support/unit_manager.rs"] mod unit_manager;`.

#![allow(dead_code)]

/// The calls that change state: every `podman` run, and every `systemctl` call
/// except the read-only `is-active`, `is-enabled` and `show` queries.
pub fn state_changes(calls: &[String]) -> Vec<String> {
	calls
		.iter()
		.filter(|call| {
			call.starts_with("podman ")
				|| call
					.strip_prefix("systemctl --user ")
					.is_some_and(|rest| !(rest.starts_with("is-") || rest.starts_with("show")))
		})
		.cloned()
		.collect()
}
