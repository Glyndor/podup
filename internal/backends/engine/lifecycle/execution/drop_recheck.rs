//! Deciding whether an operation whose response was dropped actually landed.
//!
//! The transport cannot answer it. A libpod call that is severed before its
//! response completes looks identical whether the operation ran or not (#1104),
//! and on Podman 6 under concurrency that happens on exactly the state-changing
//! calls (`exec`, `restart`, `stop`, container `DELETE`) after a slow one
//! (#1339). It is not a client deadline and not a pooled-connection race; both
//! were ruled out by measurement. The drops were measured on Podman 6.0.x and
//! 6.1.x; they only show under concurrency and were not measured again on
//! 6.2.0, so the re-check stays.
//!
//! So it is answered the way `cp` and `stats` already answer theirs: by asking
//! the observable the transport cannot see.

use crate::error::{ComposeError, Result};

use crate::engine::Engine;
use crate::libpod::API_PREFIX;

/// The identity used for a lifecycle request and its state check.
#[derive(Clone, Copy)]
pub(in crate::backends::engine) enum ContainerTarget<'a> {
	Name(&'a str),
	Id(&'a str),
}

impl<'a> ContainerTarget<'a> {
	pub(in crate::backends::engine) fn as_str(self) -> &'a str {
		match self {
			Self::Name(name) | Self::Id(name) => name,
		}
	}
}

/// What a lifecycle operation was trying to achieve.
///
/// The transport cannot say whether a dropped response means the operation
/// failed or completed and lost only its reply; the two are indistinguishable
/// at HTTP (#1104). This names the observable that answers it out of band.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::backends::engine::lifecycle) enum LifecycleGoal {
	/// `start`, `restart`: the container should be running afterwards.
	Running,
	/// `kill`, `stop`: the container should not be running afterwards.
	NotRunning,
	/// `rm`: the container should not exist afterwards. Distinct from
	/// [`Self::NotRunning`]: a stopped-but-present container satisfies that one
	/// and would read a failed removal as a success.
	Gone,
}

impl LifecycleGoal {
	/// Whether libpod's `State` satisfies this goal. `None` means the container
	/// no longer exists, which reaches `NotRunning` and `Gone`, and fails
	/// `Running`.
	///
	/// The state field is currently always lowercase (validated against
	/// `libpod/define/containerstate.go::ContainerStatus.String()`, which returns
	/// `"unknown"|"created"|...|"stopping"`) but the test is case-insensitive so
	/// a future libpod returning `Running` or `RUNNING` does not produce a
	/// false negative (#1369).
	pub(in crate::backends::engine::lifecycle) fn reached(self, state: Option<&str>) -> bool {
		let running = state.is_some_and(|s| s.eq_ignore_ascii_case("running"));
		match self {
			Self::Running => running,
			Self::NotRunning => !running,
			Self::Gone => state.is_none(),
		}
	}
}

impl Engine {
	/// Decide whether an operation whose response was dropped actually landed.
	///
	/// Shared by every state-changing call that can lose its reply, so they
	/// cannot drift into different answers to the same question, the way the
	/// lane's retry list and its flake counter drifted apart in #1104.
	///
	/// Success requires the container to have reached `goal`. Both other shapes
	/// fail closed: a container that did not reach it, and a re-check that could
	/// not be read. Neither is confirmation, and reporting success without one is
	/// the failure this exists to prevent.
	pub(in crate::backends::engine::lifecycle) async fn confirm_lost_response(
		&self,
		container: &str,
		done: &str,
		goal: LifecycleGoal,
		e: crate::libpod::PodmanError,
	) -> Result<bool> {
		self.confirm_lost_response_target(
			container,
			ContainerTarget::Name(container),
			done,
			goal,
			e,
		)
		.await
	}

	/// Keep the request identity separate from the progress row's name.
	pub(in crate::backends::engine::lifecycle) async fn confirm_lost_response_target(
		&self,
		container: &str,
		target: ContainerTarget<'_>,
		done: &str,
		goal: LifecycleGoal,
		e: crate::libpod::PodmanError,
	) -> Result<bool> {
		match self.container_state(target).await {
			Ok(state) if goal.reached(state.as_deref()) => {
				tracing::warn!(
					"{container}: {done} lost its response [{}] but the container reached \
					 {goal:?}, so the operation landed",
					e.stream_end_kind()
				);
				crate::ui::progress_line("Container", container, done);
				Ok(true)
			}
			Ok(state) => {
				tracing::warn!(
					"{container}: {done} lost its response [{}] and the container is \
					 {state:?}, not {goal:?}",
					e.stream_end_kind()
				);
				Err(ComposeError::Podman(e))
			}
			Err(recheck) => {
				tracing::warn!(
					"{container}: {done} lost its response [{}] and the state could not be \
					 re-checked: {recheck}",
					e.stream_end_kind()
				);
				Err(ComposeError::Podman(e))
			}
		}
	}

	/// libpod's `State` for one container, or `None` when it no longer exists.
	///
	/// Listed rather than inspected: the list carries `State` directly and the
	/// inspect response is several times the size for the one field wanted here
	/// (#1298). Match the exact name or ID after applying the corresponding filter.
	pub(in crate::backends::engine::lifecycle) async fn container_state(
		&self,
		target: ContainerTarget<'_>,
	) -> Result<Option<String>> {
		Ok(self.container_entry(target).await?.map(|e| e.state))
	}

	/// The whole listing entry for one container, or `None` when it no longer
	/// exists. Used where the ID or other fields are needed, not only `State`.
	pub(in crate::backends::engine) async fn container_entry(
		&self,
		target: ContainerTarget<'_>,
	) -> Result<Option<crate::libpod::types::container::ContainerListEntry>> {
		let filters = match target {
			ContainerTarget::Name(name) => serde_json::json!({ "name": [name] }),
			ContainerTarget::Id(id) => serde_json::json!({ "id": [id] }),
		};
		let path = format!(
			"{API_PREFIX}/containers/json?all=true&filters={}",
			crate::libpod::urlencoded(&filters.to_string()),
		);
		let entries = self
			.client
			.get_json::<Vec<crate::libpod::types::container::ContainerListEntry>>(&path)
			.await
			.map_err(ComposeError::Podman)?;
		Ok(entries.into_iter().find(|e| match target {
			ContainerTarget::Name(name) => {
				e.names.iter().any(|n| n.trim_start_matches('/') == name)
			}
			ContainerTarget::Id(id) => e.id == id,
		}))
	}
}
