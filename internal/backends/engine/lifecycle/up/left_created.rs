//! What a failed `up` leaves behind, and what the operator is told about it.
//!
//! A run that fails half way keeps what it created: the containers of the
//! services it got to stay on the host, in the `created` state, and nothing
//! in the output says so. The operator has to go and look for them with
//! `podman ps -a` to find out that the project is half up.
//!
//! This module names them. After a failed `up` the containers of the project
//! that are created and never started are read back from the daemon and
//! listed, so a half-started project is visible in the output of the command
//! that failed.
//!
//! The list is the state of the project when the command failed, not proof
//! that this run left those containers there. An earlier `create`, a service
//! this run did not select, or another `up` of the same project at work can
//! put a container in it. The note says what the list is and tells the
//! operator to look at the project before running the command again.
//!
//! The read is best effort on purpose. The failure that brought us here is
//! already decided, so a listing that cannot be answered must not replace it
//! and must not hold the terminal for another full client deadline.

use crate::engine::Engine;
use crate::libpod::API_PREFIX;

/// How long the listing may take before it is given up on.
///
/// The error is already decided; this look must not make a dead socket hold
/// the terminal for another full client deadline.
const LISTING_BUDGET: std::time::Duration = std::time::Duration::from_secs(10);

/// The states a container is in when it was created and never started.
///
/// Podman reports `created` for a container that exists but has not run, and
/// `configured`/`initialized` for the same thing under the other names the
/// runtime uses. The comparison is ASCII case-insensitive, because the state
/// string comes from the daemon and not from podup.
const NOT_STARTED_STATES: [&str; 3] = ["created", "configured", "initialized"];

/// The line that names the containers of the project that are created and not
/// started, or nothing at all when there are none.
///
/// The list is the state of the project when the command failed, not proof
/// that this run left those containers there: an earlier `create`, a service
/// this run did not select, or another `up` of the same project at work can
/// put a container in it. The line says what the list is and tells the
/// operator to look at the project before running the command again.
pub(super) fn left_created_note(names: &[String]) -> Option<String> {
	if names.is_empty() {
		return None;
	}
	Some(format!(
		"up did not finish. Containers of this project that are created but not started: {}. Check them with `podman ps -a` before running the command again",
		names.join(", ")
	))
}

impl Engine {
	/// The names of the project's containers that are created and not started.
	///
	/// The list is the state of the project when the command failed, not proof
	/// that this run left those containers there: an earlier `create`, a
	/// service this run did not select, or another `up` of the same project at
	/// work can put a container in it.
	///
	/// The listing is the same one `run_up` reads before it starts, scoped to
	/// the project's own label, and it is bounded by [`LISTING_BUDGET`]: a
	/// timeout or any error answers with nothing, because a failure here must
	/// never replace or delay the real error beyond the budget.
	pub(super) async fn created_not_started(&self) -> Vec<String> {
		let path = format!(
			"{API_PREFIX}/containers/json?all=true&filters={}",
			self.project_label_filter_encoded(),
		);
		let entries = match tokio::time::timeout(
			LISTING_BUDGET,
			self.client
				.get_json::<Vec<crate::libpod::types::container::ContainerListEntry>>(&path),
		)
		.await
		{
			Ok(Ok(entries)) => entries,
			// A daemon that cannot answer the listing, or one that answers it
			// with an error, leaves nothing to name. That is the right answer
			// here: the failure that brought us here is the one the operator
			// has to hear.
			Ok(Err(_)) | Err(_) => Vec::new(),
		};
		let mut names: Vec<String> = entries
			.iter()
			.filter(|entry| is_not_started(&entry.state))
			// The first name is the container's own; the others are aliases.
			.filter_map(|entry| entry.names.first())
			.map(|name| name.trim_start_matches('/'))
			// A name that is empty names nothing, so there is nobody to tell
			// the operator about.
			.filter(|name| !name.is_empty())
			.map(|name| name.to_string())
			.collect();
		names.sort();
		names.dedup();
		names
	}
}

/// Whether a container is in a state that means it was created and never
/// started.
fn is_not_started(state: &str) -> bool {
	NOT_STARTED_STATES
		.iter()
		.any(|candidate| state.eq_ignore_ascii_case(candidate))
}

#[cfg(test)]
#[path = "left_created_tests.rs"]
mod tests;
