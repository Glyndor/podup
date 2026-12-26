//! How the unit stops and restarts the container: the stop signal and timeout,
//! and the restart policy.

use crate::compose::types::{RestartPolicy, Service};
use crate::size::parse_duration_secs_rounded_up;

use super::super::{render_restart, Section};

/// Emit the stop signal and the stop timeout of the container.
pub(in super::super) fn emit_stop(service: &Service, container: &mut Section) {
	if let Some(signal) = &service.stop_signal {
		// An empty signal (`stop_signal: ""`) is skipped without a warning: it
		// is a no-op the user almost certainly did not intend, and a bare
		// `StopSignal=` would only reset the key.
		if !signal.is_empty() {
			container.add_native("StopSignal", "--stop-signal=", signal);
		}
	}
	if let Some(grace) = &service.stop_grace_period {
		// Rounded up: a grace period of half a second is a grace period, not an
		// instant kill.
		if let Some(secs) = parse_duration_secs_rounded_up(grace) {
			container.add("StopTimeout", secs.to_string());
		}
	}
}

/// Emit `Restart=` into `[Service]` and the start limits that go with it into
/// `[Unit]`, from either `restart:` or `deploy.restart_policy`. systemd reads
/// `StartLimitBurst=` and `StartLimitIntervalSec=` in `[Unit]`; in `[Service]` it
/// ignores the interval (`Unknown key 'StartLimitIntervalSec' in section
/// [Service]`), so the window of a `max_attempts` was lost.
///
/// A policy with no maximum turns systemd's start rate limit off, so a container
/// that keeps failing is restarted for as long as the policy says. A maximum
/// without a window is counted over the life of the unit.
pub(in super::super) fn emit_restart(service: &Service, unit: &mut Section, svc: &mut Section) {
	if let Some(restart) = &service.restart {
		svc.add("Restart", render_restart(restart));
		match restart {
			RestartPolicy::OnFailure {
				max_attempts: Some(n),
			} => emit_attempt_cap(*n, None, unit),
			RestartPolicy::OnFailure { max_attempts: None }
			| RestartPolicy::Always
			| RestartPolicy::UnlessStopped => emit_restart_forever(unit, svc),
			RestartPolicy::No => {}
		}
	} else if let Some(rp) = service
		.deploy
		.as_ref()
		.and_then(|d| d.restart_policy.as_ref())
	{
		// `deploy.restart_policy` is the modern equivalent of the service-level
		// `restart:` string; its `condition` maps onto the systemd `Restart=`
		// values and `max_attempts`/`window` onto the start-limit window.
		let restart = match rp.condition.as_deref() {
			Some("none") => "no",
			Some("on-failure") => "on-failure",
			// "any" (the compose default) and any unknown value restart always.
			_ => "always",
		};
		svc.add("Restart", restart.to_string());
		match (restart, rp.max_attempts) {
			("no", _) => {}
			("on-failure", Some(n)) => {
				let window = rp
					.window
					.as_deref()
					.and_then(parse_duration_secs_rounded_up);
				emit_attempt_cap(n, window, unit);
			}
			// Podman only honours `max_attempts` under `on-failure`, so any other
			// condition restarts without a limit.
			_ => emit_restart_forever(unit, svc),
		}
	}
}

/// Cap the restarts of a unit at `max`. systemd counts the first start too, so
/// `max` restarts take `max + 1` starts, with or without a window. With a window
/// those starts are counted within it. Without one the count never resets, so
/// the interval is infinite.
fn emit_attempt_cap(max: u32, window_secs: Option<u64>, unit: &mut Section) {
	match window_secs {
		Some(secs) => {
			unit.add("StartLimitBurst", max.saturating_add(1).to_string());
			unit.add("StartLimitIntervalSec", secs.to_string());
		}
		None => {
			unit.add("StartLimitBurst", max.saturating_add(1).to_string());
			unit.add("StartLimitIntervalSec", "infinity".to_string());
		}
	}
}

/// Turn the start rate limit off for a unit that restarts without a maximum, and
/// wait a second between restarts so that a crash loop does not spin.
fn emit_restart_forever(unit: &mut Section, svc: &mut Section) {
	unit.add("StartLimitIntervalSec", "0".to_string());
	svc.add("RestartSec", "1".to_string());
}

/// systemd gives a unit 90 seconds to start and to stop. Quadlet sets neither
/// from the container keys, so a `stop_grace_period` past that was cut short by
/// SIGKILL, and a `Notify=healthy` unit whose healthcheck may take longer to
/// pass was marked failed while `up` would still be waiting. The budget is
/// written only when it is past the default.
pub(in super::super) fn emit_timeouts(
	service: &Service,
	waits_for_health: bool,
	svc: &mut Section,
) {
	const SYSTEMD_DEFAULT: u64 = 90;
	// Margin for `podman rm` and the conmon round trips around the container.
	const MARGIN: u64 = 30;
	let secs = |value: Option<&String>, default: u64| {
		value
			.and_then(|v| parse_duration_secs_rounded_up(v))
			.unwrap_or(default)
	};
	if waits_for_health {
		if let Some(hc) = &service.healthcheck {
			// The longest a healthcheck takes to be declared unhealthy: the start
			// period, then every retry running for its interval and timeout
			// (compose defaults: 30s, 30s, 3).
			let retries = u64::from(hc.retries.unwrap_or(3));
			let budget = secs(hc.start_period.as_ref(), 0)
				.saturating_add(retries.saturating_mul(
					secs(hc.interval.as_ref(), 30).saturating_add(secs(hc.timeout.as_ref(), 30)),
				))
				.saturating_add(MARGIN);
			if budget > SYSTEMD_DEFAULT {
				svc.add("TimeoutStartSec", budget.to_string());
			}
		}
	}
	if let Some(grace) = service
		.stop_grace_period
		.as_deref()
		.and_then(parse_duration_secs_rounded_up)
	{
		let budget = grace.saturating_add(MARGIN);
		if budget > SYSTEMD_DEFAULT {
			svc.add("TimeoutStopSec", budget.to_string());
		}
	}
}
