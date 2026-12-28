//! The per-service units of work a lifecycle command fans out over a
//! dependency level. Each one acts on the live containers of a single service
//! and reports the first error in container order, so the rest of the level is
//! allowed to finish before the failure surfaces. The teardown path, which
//! works per container rather than per service, lives in [`super::teardown`].

use crate::backends::engine::workload::readiness::sidecar::Origin;
use crate::engine::lifecycle::drop_recheck::{ContainerTarget, LifecycleGoal};
use crate::engine::lifecycle::targets::{restart_deadline, stop_timeout_param};
use crate::engine::Engine;
use crate::error::{ComposeError, Result};
use crate::libpod::{urlencoded, API_PREFIX};

/// How long the wait that follows a kill may block before podup gives up on
/// it.
///
/// The signal has already been delivered and acknowledged by the daemon, so
/// the wait only observes the exit. A container that was SIGKILLed is reaped
/// in milliseconds, so this is generous; it is here so that a daemon that
/// takes the request and never answers it cannot pin the CLI.
const KILL_WAIT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

impl Engine {
	/// Stop a single service's live containers, as one unit of work in a
	/// concurrent level. See [`Engine::stop`]. Takes its container names from
	/// the bulk project listing (`live_project_replicas`); the per-container
	/// `acted` flag still has to come from [`Self::stop_container`] itself
	/// because the bulk helper returns names without states (#1363).
	/// Snapshot IDs select request targets while names identify progress rows.
	pub(in crate::backends::engine::lifecycle) async fn stop_one_service(
		&self,
		container_names: Vec<String>,
		ids_by_name: &std::collections::HashMap<String, String>,
		grace: i32,
		pre_stop: &[crate::compose::types::LifecycleHook],
		acted: &std::sync::atomic::AtomicBool,
	) -> Result<()> {
		let mut first_err: Option<ComposeError> = None;
		for container_name in container_names {
			let target = match ids_by_name.get(&container_name) {
				Some(id) => ContainerTarget::Id(id),
				None => ContainerTarget::Name(&container_name),
			};
			self.run_pre_stop(
				&container_name,
				target.as_str(),
				pre_stop,
				crate::engine::lifecycle::targets::stop_deadline(grace)
					.map(|budget| tokio::time::Instant::now() + budget),
			)
			.await;
			match self
				.stop_container_target(&container_name, target, grace)
				.await
			{
				Ok(true) => acted.store(true, std::sync::atomic::Ordering::Relaxed),
				Ok(false) => {
					tracing::debug!("{container_name}: not running, stop is a no-op");
				}
				Err(e) => {
					first_err.get_or_insert(e);
				}
			}
		}
		first_err.map_or(Ok(()), Err)
	}

	/// Start a single service's live containers, recording in `any_live` whether
	/// the service had any container to act on. See [`Engine::start`].
	pub(in crate::backends::engine::lifecycle) async fn start_one_service(
		&self,
		container_names: Vec<String>,
		service: &crate::compose::types::Service,
		any_live: &std::sync::atomic::AtomicBool,
	) -> Result<()> {
		if container_names.is_empty() {
			return Ok(());
		}
		any_live.store(true, std::sync::atomic::Ordering::Relaxed);
		let mut first_err: Option<ComposeError> = None;
		for container_name in container_names {
			let path = format!(
				"{API_PREFIX}/containers/{}/start",
				urlencoded(&container_name),
			);
			let started = self
				.run_lifecycle_op(&path, &container_name, "Started", LifecycleGoal::Running)
				.await;
			// Only a container this call started is settled; a 404 or a 304 is a no-op.
			let settled = match started {
				Ok(true) => {
					self.settle_sidecar(&container_name, service, Origin::StartedNow)
						.await
				}
				Ok(false) => Ok(()),
				Err(e) => Err(e),
			};
			if let Err(e) = settled {
				first_err.get_or_insert(e);
			}
		}
		first_err.map_or(Ok(()), Err)
	}

	/// Restart a single service's live containers. `done` is the log verb
	/// (`restarted` for a direct target, `cascade-restarted` for a dependent).
	pub(in crate::backends::engine::lifecycle) async fn restart_one_service(
		&self,
		container_names: Vec<String>,
		grace: i32,
		service: &crate::compose::types::Service,
		done: &str,
		acted: &std::sync::atomic::AtomicBool,
	) -> Result<()> {
		let deadline = restart_deadline(grace)?;
		let mut first_err: Option<ComposeError> = None;
		for container_name in container_names {
			// The hooks share one budget per container. The following request
			// receives its own full deadline.
			self.run_pre_stop(
				&container_name,
				&container_name,
				&service.pre_stop,
				deadline.map(|budget| tokio::time::Instant::now() + budget),
			)
			.await;
			// Single atomic restart (no visible stopped window) instead of a
			// stop+start round-trip.
			let restart_path = format!(
				"{API_PREFIX}/containers/{}/restart?timeout={}",
				urlencoded(&container_name),
				stop_timeout_param(grace),
			);
			// The daemon is told how long it may take to stop the container, so
			// the client has to be willing to wait at least that long: the
			// read timeout would cut a restart that is still inside the
			// grace the user or the service asked for. `restart_deadline` derives
			// the bound from the same grace, and leaves the call uncapped for
			// the `-1` that means "wait indefinitely".
			match self
				.run_lifecycle_op_within(
					&restart_path,
					&container_name,
					done,
					LifecycleGoal::Running,
					deadline,
				)
				.await
			{
				Ok(true) => {
					acted.store(true, std::sync::atomic::Ordering::Relaxed);
					if let Err(e) = self
						.settle_sidecar(&container_name, service, Origin::StartedNow)
						.await
					{
						first_err.get_or_insert(e);
					}
				}
				Ok(false) => {}
				Err(e) => {
					first_err.get_or_insert(e);
				}
			}
		}
		first_err.map_or(Ok(()), Err)
	}

	/// Send `signal` to a single service's live containers. See [`Engine::kill`].
	pub(in crate::backends::engine::lifecycle) async fn kill_one_service(
		&self,
		container_names: Vec<String>,
		signal: &str,
		acted: &std::sync::atomic::AtomicBool,
	) -> Result<()> {
		let mut first_err: Option<ComposeError> = None;
		// The Docker compat `/kill` handler blocks on the container when the
		// signal is SIGKILL/KILL/9 (or 0), and returns once the container has
		// exited or stopped; the libpod handler replies immediately. The
		// compensation is a follow-up `wait?condition=stopped` for those
		// signals only; SIGTERM etc. are answered promptly either way, and
		// skipping the wait is what keeps `kill -s SIGTERM <id>` from pinning
		// the caller behind every container the user happens to target.
		let wait_for_exit =
			crate::engine::lifecycle::commands::kill_signal::must_wait_after_kill(signal);
		for container_name in container_names {
			let path = format!(
				"{API_PREFIX}/containers/{}/kill?signal={}",
				urlencoded(&container_name),
				urlencoded(signal),
			);
			match self
				.run_lifecycle_op(&path, &container_name, "Killed", LifecycleGoal::NotRunning)
				.await
			{
				Ok(true) => {
					acted.store(true, std::sync::atomic::Ordering::Relaxed);
					if wait_for_exit {
						self.wait_after_kill(&container_name, KILL_WAIT_TIMEOUT)
							.await;
					}
				}
				Ok(false) => {}
				Err(e) => {
					first_err.get_or_insert(e);
				}
			}
		}
		first_err.map_or(Ok(()), Err)
	}

	/// Block until `container` is exited or stopped, the way the Docker
	/// compat `/kill` handler did for SIGKILL/0.
	///
	/// Bounded by `budget`: the kill itself has already been delivered and
	/// acknowledged, so this wait only observes the exit. A daemon that takes
	/// the request and never answers it must not pin the CLI forever. A
	/// timeout here is logged at warn and not promoted to an error, because
	/// the signal was delivered and the container is left to settle on its
	/// own.
	async fn wait_after_kill(&self, container: &str, budget: std::time::Duration) {
		let path = format!(
			"{API_PREFIX}/containers/{}/wait?condition=stopped",
			urlencoded(container),
		);
		let wait = self.client.post_empty_json_unbounded::<i64>(&path);
		match tokio::time::timeout(budget, wait).await {
			Ok(Ok(_code)) => {}
			Ok(Err(e)) => {
				tracing::warn!(
					"kill {container}: wait for exited/stopped did not complete [{e}]; \
					 the container is left to settle on its own"
				);
			}
			Err(_elapsed) => {
				tracing::warn!(
					"kill {container}: wait for exited/stopped did not complete in time; \
					 the container is left to settle on its own"
				);
			}
		}
	}

	/// Remove a single service's containers. See [`Engine::rm_with_options`].
	pub(in crate::backends::engine::lifecycle) async fn rm_one_service(
		&self,
		container_names: Vec<String>,
		force: bool,
		remove_volumes: bool,
		acted: &std::sync::atomic::AtomicBool,
	) -> Result<()> {
		let mut first_err: Option<ComposeError> = None;
		for container_name in container_names {
			let path =
				crate::engine::lifecycle::container_rm_path(&container_name, remove_volumes, force);
			// The row opens with its working verb so it carries a start time and
			// `Removed` comes with the elapsed time, the way `down` reports the
			// same removal (#1686). Every arm closes the row: one left at
			// `Removing` would be flushed as such by the plain sink.
			crate::ui::progress::start("Container", &container_name, "Removing");
			match self.client.delete_existed(&path).await {
				// Only report a removal that actually happened: a phantom
				// (never-created) container 404s and must not be logged as
				// "removed".
				Ok(true) => {
					acted.store(true, std::sync::atomic::Ordering::Relaxed);
					crate::ui::progress_line("Container", &container_name, "Removed");
				}
				Ok(false) => crate::ui::progress_line("Container", &container_name, "Absent"),
				// Without `--force`, Podman refuses to remove a container that is
				// running or paused, and what it answers is not a stable signal:
				// 6.2.0 sends a 500 ("container state improper"), another
				// version a 409. docker compose rm skips such a container rather
				// than aborting, so the container is asked what state it is in,
				// and a live one is skipped with a warning while later stopped
				// containers still get removed. Any other failure stays an error.
				Err(e) if !force => match self.live_state(&container_name).await {
					Some(state) => {
						crate::ui::progress_line("Container", &container_name, "Skipped");
						tracing::warn!(
							"{container_name} is {state}; skipping (pass -f to force removal)"
						);
					}
					None => {
						crate::ui::progress_line("Container", &container_name, "Failed");
						first_err.get_or_insert(ComposeError::Podman(e));
					}
				},
				Err(e) => {
					crate::ui::progress_line("Container", &container_name, "Failed");
					first_err.get_or_insert(ComposeError::Podman(e));
				}
			}
		}
		first_err.map_or(Ok(()), Err)
	}

	/// `running` or `paused` when the container is in a state `rm` must not
	/// remove without `--force`, and `None` for any other state or when the
	/// container cannot be inspected (the caller then keeps the original error).
	async fn live_state(&self, container_name: &str) -> Option<&'static str> {
		let path = format!(
			"{API_PREFIX}/containers/{}/json",
			urlencoded(container_name)
		);
		let info = self
			.client
			.get_json::<crate::libpod::types::container::ContainerInspect>(&path)
			.await
			.ok()?;
		match info.state?.status?.to_ascii_lowercase().as_str() {
			"running" | "restarting" | "stopping" => Some("running"),
			"paused" => Some("paused"),
			_ => None,
		}
	}

	/// Pause or unpause a single service's live containers, treating a state
	/// mismatch as an idempotent no-op. `endpoint` is `pause`/`unpause`.
	pub(in crate::backends::engine::lifecycle) async fn idempotent_state_service(
		&self,
		container_names: Vec<String>,
		endpoint: &str,
		done: &str,
		acted: &std::sync::atomic::AtomicBool,
	) -> Result<()> {
		let mut first_err: Option<ComposeError> = None;
		for container_name in container_names {
			let path = format!(
				"{API_PREFIX}/containers/{}/{endpoint}",
				urlencoded(&container_name),
			);
			match self
				.run_idempotent_state_op(&path, &container_name, done)
				.await
			{
				Ok(true) => acted.store(true, std::sync::atomic::Ordering::Relaxed),
				Ok(false) => {}
				Err(e) => {
					first_err.get_or_insert(e);
				}
			}
		}
		first_err.map_or(Ok(()), Err)
	}
}

#[cfg(all(test, unix))]
#[path = "service_ops_tests.rs"]
mod tests;
