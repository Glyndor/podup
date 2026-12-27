//! Health and completion polling for service dependency ordering.
//!
//! [`Engine::wait_healthy`] polls until the container reports `healthy` (used when
//! a dependent service declares `condition: service_healthy`).
//! [`Engine::wait_completed`] polls until the container exits with code 0 (used for
//! `condition: service_completed_successfully`).

use std::time::Duration;

use serde::Deserialize;

use crate::compose::types::{ComposeFile, Service};
use crate::error::{ComposeError, Result};
use crate::libpod::types::container::ContainerInspect;
use crate::libpod::API_PREFIX;

use crate::engine::Engine;

/// Response from `GET {API_PREFIX}/containers/{name}/healthcheck`, which *runs*
/// the container's healthcheck on demand and reports the resulting status.
#[derive(Deserialize)]
struct HealthCheckRun {
	#[serde(rename = "Status")]
	status: Option<String>,
}

/// Per-poll verdict while waiting for `service_healthy`.
enum HealthVerdict {
	/// The runtime reports the container as `healthy`.
	Healthy,
	/// The container has no effective healthcheck, so `healthy` is unreachable;
	/// treat the dependency as satisfied rather than blocking until timeout.
	NoHealthcheck,
	/// The container has already exited non-zero. It can never become healthy and
	/// the service failed to start, so the wait must fail rather than report the
	/// dependency satisfied. Carries the exit code.
	Failed { code: i64, oom_killed: Option<bool> },
	/// Not healthy yet; keep polling.
	Pending,
}

/// Classify a container inspect while waiting for `service_healthy`.
///
/// Pure decision logic for [`Engine::wait_healthy`], split out so the gating
/// behaviour can be unit-tested without a live Podman socket.
fn classify_health(info: &ContainerInspect) -> HealthVerdict {
	if let Some(state) = &info.state {
		// A container that has already exited can never become healthy. If it
		// exited non-zero the service failed to start, so fail the wait instead of
		// reporting it satisfied (which would mask the failure in `up --wait`/CI).
		// An exit code of 0 is a one-shot that completed; let it fall through.
		//
		// This is read before the health status, because the status is the last
		// one the daemon recorded and it is not cleared when the container dies:
		// a container that was healthy and then exited with a failure still says
		// "healthy", and that stale answer must not hide the failure.
		if state.status.as_deref() == Some("exited") {
			let code = state.exit_code.unwrap_or(0);
			if code != 0 {
				return HealthVerdict::Failed {
					code,
					oom_killed: state.oom_killed,
				};
			}
		}
		if let Some(health) = &state.health {
			if health.status.as_deref() == Some("healthy") {
				return HealthVerdict::Healthy;
			}
		}
	}
	if !info
		.config
		.as_ref()
		.map(|c| c.has_healthcheck())
		.unwrap_or(false)
	{
		return HealthVerdict::NoHealthcheck;
	}
	HealthVerdict::Pending
}

/// The memory limit the container was created with, in bytes; `None` when it
/// was created without one. Podman reports `Memory: 0` for no limit.
pub(super) fn memory_limit(info: &ContainerInspect) -> Option<i64> {
	info.host_config
		.as_ref()
		.and_then(|h| h.memory)
		.filter(|bytes| *bytes > 0)
}

/// Exit code 137 is only SIGKILL, so without the engine's word nothing is claimed.
pub(super) fn exited_error(
	container: &str,
	code: i64,
	oom_killed: Option<bool>,
	limit: Option<i64>,
) -> ComposeError {
	if oom_killed == Some(true) {
		ComposeError::WaitServiceOutOfMemory {
			container: container.to_string(),
			code,
			limit,
		}
	} else {
		ComposeError::WaitServiceExited {
			container: container.to_string(),
			code,
		}
	}
}

/// How often the health *status* is read while waiting between check runs.
///
/// Reading is a plain inspect: it does not execute the healthcheck, so it costs
/// a request and nothing inside the container. Podman runs the check on its own
/// schedule where systemd is available, and this is what notices promptly when
/// it does: previously the status was only ever looked at once per `interval`,
/// so a container that turned healthy just after a probe went unnoticed for the
/// rest of the window.
const STATUS_READ_INTERVAL: Duration = Duration::from_millis(150);

/// Lower bound on how often podup will *run* a healthcheck.
///
/// Running is not free (it executes the command inside the container) so an
/// `interval` of `10ms` must not turn into a hundred executions a second.
const MIN_RUN_INTERVAL: Duration = Duration::from_millis(100);

/// The interval Docker uses for a healthcheck that sets none.
const DOCKER_INTERVAL: Duration = Duration::from_secs(30);

/// The retries Docker allows for a healthcheck that sets none.
const DOCKER_RETRIES: u32 = 3;

/// How often podup runs a healthcheck whose compose file sets no interval.
const DEFAULT_RUN_INTERVAL: Duration = Duration::from_secs(2);

/// A healthcheck interval in nanoseconds as a duration, floored at
/// [`MIN_RUN_INTERVAL`]. Zero and `None` are unset.
fn interval_duration(nanos: Option<i64>) -> Option<Duration> {
	nanos
		.filter(|n| *n > 0)
		.map(|n| Duration::from_nanos(n as u64).max(MIN_RUN_INTERVAL))
}

/// Compute the `(run_interval, budget)` for [`Engine::wait_healthy`] from a
/// healthcheck's `interval`/`start_period`/`retries`, in nanoseconds and a
/// count. `None`, and a zero interval, start period or retry count, is unset.
///
/// `probe_interval` is the interval the compose file sets. `interval` is the
/// effective one: the compose file's where it sets one, the container's
/// effective healthcheck's otherwise, so an image's own timing counts towards
/// the budget. `run_interval` is how often podup actively executes the check. It
/// follows the compose file alone and is [`DEFAULT_RUN_INTERVAL`] when that
/// sets none, so an image's interval does not slow the probing down. Unset
/// retries take Docker's default, and an unset interval Docker's 30 s.
///
/// `budget` is how long the wait keeps trying. Sub-second intervals are honoured
/// down to [`MIN_RUN_INTERVAL`], so asking for `500ms` polling gives `500ms`
/// polling. Pure so the timing is unit-testable.
fn health_poll_plan(
	probe_interval: Option<i64>,
	interval: Option<i64>,
	start_period: Option<i64>,
	retries: Option<i64>,
) -> (Duration, Duration) {
	let run_interval = interval_duration(probe_interval).unwrap_or(DEFAULT_RUN_INTERVAL);
	let budget_interval = interval_duration(interval).unwrap_or(DOCKER_INTERVAL);
	let start = start_period
		.filter(|n| *n > 0)
		.map(|n| Duration::from_nanos(n as u64))
		.unwrap_or_default();
	// A zero is unset to the engine, which counts the attempts it makes with its
	// own default, so the wait counts the same number. A count past what a u32
	// holds saturates at the largest one: a file that asks for more retries waits
	// at least as long as one that asks for the largest count.
	let retries = retries
		.filter(|n| *n > 0)
		.map(|n| u32::try_from(n).unwrap_or(u32::MAX))
		.unwrap_or(DOCKER_RETRIES);
	// Expressed as time rather than as a probe count: a count stopped meaning a
	// duration once the wait polls at two cadences.
	// Saturating all the way: `interval` and `retries` come from the compose file
	// or the image, and a product that saturates to `Duration::MAX` must not then
	// overflow when `start_period` is added to it.
	let budget = budget_interval
		.saturating_mul(retries)
		.saturating_add(start);
	(run_interval, budget)
}

/// Poll iterations to actually run, given the healthcheck poll-plan and an
/// optional `--wait-timeout`.
///
/// `--wait-timeout` must be able to *extend* the wait, not merely cap it: a
/// healthcheck with a short `interval × retries` budget would otherwise time
/// out long before a generous `--wait-timeout` elapsed. So when a wait-timeout
/// is given we run at least enough iterations to cover it (plus a small margin),
/// letting the outer `--wait-timeout` deadline, not the poll plan, decide when
/// to give up. Without a wait-timeout the poll plan governs unchanged. Pure so
/// the budget arithmetic is unit-tested without a live socket.
fn effective_budget(
	run_interval: Duration,
	plan_budget: Duration,
	wait_timeout: Option<Duration>,
) -> Duration {
	match wait_timeout {
		// Two extra run intervals so this wait outlasts the outer deadline,
		// ensuring an exhausted wait surfaces as the `--wait-timeout` error
		// rather than a spurious health-check timeout that fired just early.
		// `--wait-timeout` is a bare `u64` of seconds, so `wt` can be `Duration::MAX`
		// for the cost of typing a number; the sum saturates instead of panicking.
		Some(wt) => plan_budget.max(wt.saturating_add(run_interval.saturating_mul(2))),
		None => plan_budget,
	}
}

/// How far ahead a deadline is put when the budget is too large for the clock
/// to represent. Thirty years, the same stand-in tokio uses internally: no wait
/// outlives it, and it is far from the clock's own limit.
const FAR_FUTURE: Duration = Duration::from_secs(60 * 60 * 24 * 365 * 30);

/// The instant `budget` from now. `Instant + Duration` panics when the sum does
/// not fit, and `budget` can be `Duration::MAX` (see [`effective_budget`]).
fn deadline_after(budget: Duration) -> tokio::time::Instant {
	let now = tokio::time::Instant::now();
	now.checked_add(budget).unwrap_or(now + FAR_FUTURE)
}

impl Engine {
	/// Wait until every targeted service's replicas are healthy (`up
	/// --wait`). A service with no effective healthcheck is treated as ready
	/// once started. All services when `target_services` is empty.
	pub async fn wait_services_healthy(
		&self,
		file: &ComposeFile,
		target_services: &[String],
	) -> Result<()> {
		self.wait_services_healthy_within(file, target_services, None)
			.await
	}

	/// As [`wait_services_healthy`](Self::wait_services_healthy), but a
	/// `Some(wait_timeout)` extends each service's poll budget to cover the
	/// supplied `--wait-timeout` (rather than only capping it). The caller still
	/// wraps the whole wait in a hard `--wait-timeout` deadline, which becomes
	/// the authoritative limit; this just stops the per-service poll plan from
	/// giving up early and reporting a misleading health-check timeout.
	pub async fn wait_services_healthy_within(
		&self,
		file: &ComposeFile,
		target_services: &[String],
		wait_timeout: Option<Duration>,
	) -> Result<()> {
		// The containers a wait has to cover come from the runtime, not from
		// the compose file: a `scale` from an earlier command created
		// replicas the file does not name, and a one-off container carries
		// the service label without being one of the service's replicas. The
		// file's own names are the fallback for a service the runtime knows
		// nothing about, so a never-created service is still asked about by
		// name.
		let plans: Vec<(&String, &Service, Vec<String>)> = file
			.services
			.iter()
			.filter(|(name, _)| {
				target_services.is_empty() || target_services.iter().any(|t| t == *name)
			})
			.map(|(name, service)| (name, service, self.replica_names(name, service)))
			.collect();
		// A service the file gives no replicas has nothing to wait for, so
		// the runtime is asked only when there is something to ask about.
		let live = if plans.iter().any(|(_, _, names)| !names.is_empty()) {
			match self.live_service_replicas().await {
				Ok(live) => Some(live),
				Err(_) => {
					tracing::debug!(
						"the project listing failed; the compose file's replicas are used instead"
					);
					None
				}
			}
		} else {
			None
		};
		// Poll services concurrently: each `wait_healthy` is its own poll loop, so
		// total `--wait` latency is the slowest service, not the sum of all.
		let waits = plans.into_iter().flat_map(|(name, service, static_names)| {
			let names = match live.as_ref().and_then(|live| live.get(name)) {
				Some(names) if !names.is_empty() => names.clone(),
				_ => static_names,
			};
			// Every replica of the service is waited on, not just the first
			// one: a healthy first replica says nothing about the others,
			// and a service scaled to zero has no container to ask about.
			names.into_iter().map(move |container| async move {
				self.wait_healthy(&container, service, wait_timeout).await?;
				self.wait_stable(&container, wait_timeout).await
			})
		});
		futures_util::future::try_join_all(waits).await?;
		Ok(())
	}

	/// Poll a container until its health status is `healthy` or timeout.
	///
	/// Runs the healthcheck every 2 s, or at the compose file's interval when it
	/// sets one, for a budget of its interval times its retries plus its start
	/// period, so a slow-starting service is not timed out early. The interval,
	/// retries and start period are the compose file's where it sets one, else the
	/// container's effective healthcheck's, else Docker's (30 s, three retries).
	///
	/// The wait is driven by the container's *effective* healthcheck reported by
	/// the runtime, so healthchecks inherited from the image count too, not just
	/// those declared in compose. If the container has no effective healthcheck at
	/// all (none in the image or compose), it can never report `healthy`, so the
	/// wait short-circuits as satisfied rather than blocking until timeout.
	pub(in crate::backends::engine) async fn wait_healthy(
		&self,
		container_name: &str,
		service: &Service,
		wait_timeout: Option<Duration>,
	) -> Result<()> {
		// One inspect decides the short-circuits: already healthy, or no effective
		// healthcheck at all (image or compose), in which case a server-side
		// `wait?condition=healthy` would block forever, so treat it as satisfied.
		let info = self
			.client
			.get_json::<crate::libpod::types::container::ContainerInspect>(&format!(
				"{API_PREFIX}/containers/{}/json",
				crate::libpod::urlencoded(container_name),
			))
			.await
			.map_err(ComposeError::Podman)?;
		match classify_health(&info) {
			HealthVerdict::Healthy => return Ok(()),
			HealthVerdict::NoHealthcheck => {
				tracing::debug!(
					"{container_name} has no effective healthcheck; treating service_healthy as satisfied"
				);
				return Ok(());
			}
			HealthVerdict::Failed { code, oom_killed } => {
				return Err(exited_error(
					container_name,
					code,
					oom_killed,
					memory_limit(&info),
				));
			}
			HealthVerdict::Pending => {}
		}
		// The budget takes the compose file's timing where it sets a value, and the
		// container's effective healthcheck, the image's included, where it does
		// not. The run cadence takes only the compose file's interval. That is why
		// the plan is worked out after the inspect.
		let hc = service.healthcheck.as_ref();
		let effective = info.config.as_ref().and_then(|c| c.healthcheck.as_ref());
		// A zero is unset, as it is for Docker, so it does not hide the image's value.
		let declared = |text: Option<&str>| {
			text.and_then(crate::size::parse_duration_nanos)
				.filter(|n| *n > 0)
		};
		let compose_interval = declared(hc.and_then(|h| h.interval.as_deref()));
		let (run_interval, plan_budget) = health_poll_plan(
			compose_interval,
			compose_interval.or(effective.map(|e| e.interval)),
			declared(hc.and_then(|h| h.start_period.as_deref()))
				.or(effective.map(|e| e.start_period)),
			hc.and_then(|h| h.retries)
				.filter(|r| *r > 0)
				.map(i64::from)
				.or(effective.map(|e| e.retries).filter(|r| *r > 0)),
		);
		// `--wait-timeout` extends the budget so it, not the (often shorter)
		// healthcheck interval×retries plan, decides when the wait gives up.
		let budget = effective_budget(run_interval, plan_budget, wait_timeout);

		// Actively drive the healthcheck on demand. A server-side
		// `wait?condition=healthy` only returns once the health *status* flips to
		// `healthy`, but Podman updates that status only when the healthcheck runs
		// and it schedules those runs via systemd transient timers. Without
		// systemd (containers, minimal hosts) the timer never fires and the status
		// stays `starting`, so the wait would block until the whole budget elapsed.
		//
		// `GET {API_PREFIX}/containers/{name}/healthcheck` *runs* the check and
		// returns the resulting status, so polling it works with or without
		// systemd. Extra on-demand runs on a
		// systemd host are harmless.
		let path = format!(
			"{API_PREFIX}/containers/{}/healthcheck",
			crate::libpod::urlencoded(container_name),
		);
		// Two cadences, because running a check and observing its result are not
		// the same cost. Running executes a command inside the container, so it
		// happens at the interval the compose file asked for, or every 2 s when
		// it asks for none.
		// Observing is a plain inspect, so it happens often: Podman runs the
		// check on its own systemd schedule where one exists, and this is what
		// notices promptly when it does.
		//
		// Before, the status was read only once per run, so a container that
		// turned healthy a moment after a probe went unseen for the rest of the
		// interval: measured at 2507ms to notice a service healthy at ~1200ms,
		// against 1706ms for docker compose (#1147).
		let inspect_path = format!(
			"{API_PREFIX}/containers/{}/json",
			crate::libpod::urlencoded(container_name),
		);
		let deadline = deadline_after(budget);
		let mut next_run = tokio::time::Instant::now();
		while tokio::time::Instant::now() < deadline {
			if tokio::time::Instant::now() >= next_run {
				match self.client.get_json::<HealthCheckRun>(&path).await {
					Ok(run) if run.status.as_deref() == Some("healthy") => return Ok(()),
					Ok(_) => {}
					// A transient error (container not yet running, 409, 500, …)
					// just means "not healthy yet", so keep going rather than
					// failing hard.
					Err(e) => {
						tracing::debug!("{container_name} healthcheck run failed: {e}");
						// A failed run can be the container having exited under it.
						// Read its state once: a healthy one ends the wait, a non-zero exit fails it now,
						// anything else keeps polling as before.
						if let Ok(info) = self
							.client
							.get_json::<ContainerInspect>(&inspect_path)
							.await
						{
							let verdict = classify_health(&info);
							if matches!(verdict, HealthVerdict::Healthy) {
								return Ok(());
							}
							if let HealthVerdict::Failed { code, oom_killed } = verdict {
								return Err(exited_error(
									container_name,
									code,
									oom_killed,
									memory_limit(&info),
								));
							}
						}
					}
				}
				next_run = tokio::time::Instant::now() + run_interval;
			} else if let Ok(info) = self
				.client
				.get_json::<crate::libpod::types::container::ContainerInspect>(&inspect_path)
				.await
			{
				match classify_health(&info) {
					HealthVerdict::Healthy => return Ok(()),
					HealthVerdict::Failed { code, oom_killed } => {
						return Err(exited_error(
							container_name,
							code,
							oom_killed,
							memory_limit(&info),
						))
					}
					_ => {}
				}
			}
			let nap = STATUS_READ_INTERVAL.min(run_interval);
			tokio::time::sleep(
				nap.min(deadline.saturating_duration_since(tokio::time::Instant::now())),
			)
			.await;
		}
		Err(ComposeError::HealthCheckTimeout(container_name.into()))
	}

	/// Wait until a container exits, then require status 0.
	///
	/// Blocks server-side on `wait?condition=stopped` (which returns the exit
	/// code) instead of polling inspect, bounded by a 600 s client-side timeout.
	/// Errors if the container exits non-zero or the deadline is exceeded.
	pub(in crate::backends::engine) async fn wait_completed(
		&self,
		container_name: &str,
	) -> Result<()> {
		let path = format!(
			"{API_PREFIX}/containers/{}/wait?condition=stopped",
			crate::libpod::urlencoded(container_name),
		);
		let budget = std::time::Duration::from_secs(600);
		match tokio::time::timeout(budget, self.client.post_empty_json_unbounded::<i64>(&path))
			.await
		{
			Ok(Ok(0)) => Ok(()),
			Ok(Ok(code)) => Err(ComposeError::HealthCheckTimeout(format!(
				"{container_name} exited with non-zero status {code}"
			))),
			Ok(Err(e)) => {
				tracing::debug!("{container_name} wait?condition=stopped failed: {e}");
				Err(ComposeError::HealthCheckTimeout(container_name.into()))
			}
			Err(_elapsed) => Err(ComposeError::HealthCheckTimeout(container_name.into())),
		}
	}
}

#[cfg(test)]
#[path = "health_tests.rs"]
mod tests;

/// The replicas a wait has to cover.
#[cfg(all(test, unix))]
#[path = "replica_tests.rs"]
mod replica_tests;

/// The timing a wait takes from the container when the compose file sets none of it.
#[cfg(all(test, unix))]
#[path = "health_timing_tests.rs"]
mod timing_tests;

#[cfg(test)]
#[path = "health_budget_tests.rs"]
mod budget_tests;
