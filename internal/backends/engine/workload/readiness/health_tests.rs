use super::*;

fn inspect(json: &str) -> ContainerInspect {
	serde_json::from_str(json).expect("fixture parses")
}

// --- wait_healthy poll plan (#418) ---------------------------------------

#[test]
fn poll_plan_defaults_match_legacy_60s() {
	// No healthcheck timing set → 2s between runs, 30 runs (60s budget).
	assert_eq!(
		super::health_poll_plan(None, None, None),
		(Duration::from_secs(2), Duration::from_secs(60))
	);
}

#[test]
fn poll_plan_uses_interval_and_honors_start_period() {
	// interval=10s, start_period=60s, retries=3 → run every 10s, budget
	// 3×10s + 60s.
	let (run, budget) = super::health_poll_plan(Some("10s"), Some("60s"), Some(3));
	assert_eq!(
		(run, budget),
		(Duration::from_secs(10), Duration::from_secs(90))
	);
}

/// A sub-second interval used to be discarded and replaced by the 2s
/// default, so asking for 500ms polling produced *slower* polling than
/// asking for 1s, the opposite of the request (#1147). It is honoured now,
/// with a floor so `10ms` cannot become a hundred check executions a second.
#[test]
fn poll_plan_honours_a_sub_second_interval() {
	let (run, _) = super::health_poll_plan(Some("500ms"), None, Some(5));
	assert_eq!(run, Duration::from_millis(500));
}

#[test]
fn poll_plan_floors_a_pathological_interval() {
	let (run, _) = super::health_poll_plan(Some("1ms"), None, Some(5));
	assert_eq!(run, super::MIN_RUN_INTERVAL);
}

/// Reading the status must never be slower than running the check, or the
/// fast observation path would be pointless.
#[test]
fn the_status_read_is_never_slower_than_the_default_run() {
	assert!(super::STATUS_READ_INTERVAL < Duration::from_secs(2));
}

// --- effective_budget (--wait-timeout, #891) -----------------------------

#[test]
fn budget_without_wait_timeout_uses_the_plan() {
	let plan = Duration::from_secs(60);
	assert_eq!(
		super::effective_budget(Duration::from_secs(2), plan, None),
		plan
	);
}

#[test]
fn budget_extends_to_cover_wait_timeout() {
	// A short plan must not cut a generous --wait-timeout short.
	let b = super::effective_budget(
		Duration::from_secs(10),
		Duration::from_secs(10),
		Some(Duration::from_secs(120)),
	);
	assert!(b > Duration::from_secs(120), "{b:?}");
}

#[test]
fn budget_keeps_the_larger_plan() {
	// A generous plan is not shortened by a small --wait-timeout.
	let b = super::effective_budget(
		Duration::from_secs(2),
		Duration::from_secs(200),
		Some(Duration::from_secs(10)),
	);
	assert_eq!(b, Duration::from_secs(200));
}

#[test]
fn health_reported_healthy() {
	let info = inspect(r#"{"State":{"Status":"running","Health":{"Status":"healthy"}}}"#);
	assert!(matches!(classify_health(&info), HealthVerdict::Healthy));
}

#[test]
fn health_no_effective_healthcheck_is_satisfied() {
	// A disabled healthcheck (Test ["NONE"]) can never report healthy, so the
	// dependency short-circuits as satisfied rather than blocking to timeout.
	let info =
		inspect(r#"{"State":{"Status":"running"},"Config":{"Healthcheck":{"Test":["NONE"]}}}"#);
	assert!(matches!(
		classify_health(&info),
		HealthVerdict::NoHealthcheck
	));
}

#[test]
fn health_starting_with_healthcheck_pends() {
	let info = inspect(
		r#"{"State":{"Status":"running","Health":{"Status":"starting"}},"Config":{"Healthcheck":{"Test":["CMD","true"]}}}"#,
	);
	assert!(matches!(classify_health(&info), HealthVerdict::Pending));
}

#[test]
fn health_exited_nonzero_fails() {
	// A no-healthcheck service that crashed during the wait must fail, not be
	// reported satisfied (the `up --wait` masking bug).
	let info = inspect(r#"{"State":{"Status":"exited","ExitCode":7}}"#);
	assert!(matches!(classify_health(&info), HealthVerdict::Failed(7)));
}

#[test]
fn an_earlier_health_does_not_hide_a_failed_exit() {
	// The health status is the last one the daemon recorded, and it is not
	// cleared when the container dies. A container that was healthy and then
	// exited with a failure still says "healthy", and reporting it as ready
	// masked the failure the wait exists to catch.
	let info =
		inspect(r#"{"State":{"Status":"exited","ExitCode":7,"Health":{"Status":"healthy"}}}"#);
	assert!(matches!(classify_health(&info), HealthVerdict::Failed(7)));
}

#[test]
fn health_exited_zero_is_satisfied() {
	// A one-shot that completed cleanly with no healthcheck is still satisfied.
	let info = inspect(r#"{"State":{"Status":"exited","ExitCode":0}}"#);
	assert!(matches!(
		classify_health(&info),
		HealthVerdict::NoHealthcheck
	));
}

// --- budgets that do not fit a Duration ----------------------------------
//
// `interval`, `retries` and `start_period` come from the compose file and
// `--wait-timeout` from the command line. Each was added or multiplied with a
// plain operator somewhere on the way to `Instant::now() + budget`, so a large
// enough value aborted the process instead of waiting a very long time.

#[test]
fn poll_plan_with_the_largest_interval_and_retries_does_not_overflow() {
	// 9223372036 s is the longest interval `parse_duration_nanos` accepts;
	// times 4294967295 retries already saturates, and `start_period` is added.
	let (run, budget) = super::health_poll_plan(Some("9223372036s"), Some("1s"), Some(u32::MAX));
	assert_eq!(run, Duration::from_nanos(9_223_372_036_000_000_000));
	assert_eq!(budget, Duration::MAX);
}

#[test]
fn budget_with_the_largest_wait_timeout_does_not_overflow() {
	let b = super::effective_budget(
		Duration::from_secs(2),
		Duration::from_secs(60),
		Some(Duration::from_secs(u64::MAX)),
	);
	assert_eq!(b, Duration::MAX);
}

#[test]
fn a_deadline_that_does_not_fit_the_clock_is_far_away_not_a_panic() {
	let now = tokio::time::Instant::now();
	let deadline = super::deadline_after(Duration::MAX);
	assert!(deadline > now + Duration::from_secs(60 * 60 * 24 * 365));
	// An ordinary budget is exactly that far ahead, not rounded to the stand-in.
	let near = super::deadline_after(Duration::from_secs(5));
	assert!(near < now + Duration::from_secs(60));
}

// --- a failed healthcheck run while waiting (up --wait) ------------------
//
// Running the check goes to the runtime; when it fails, the container may have
// exited under it. Each run is then an error, so the wait must read the state
// itself, or a crash is ignored until the whole budget runs out.

/// The fake socket is a Unix socket, so these tests run only on unix.
#[cfg(unix)]
mod failed_run {
	use std::sync::atomic::{AtomicUsize, Ordering};

	use crate::engine::fake_podman::{self, FakePodman};
	use crate::engine::Engine;
	use crate::error::ComposeError;

	/// Running, with a healthcheck, not healthy yet.
	const STARTING: &str = r#"{"State":{"Status":"running","Health":{"Status":"starting"}},"Config":{"Healthcheck":{"Test":["CMD","true"]}}}"#;
	const HEALTHY: &str = r#"{"State":{"Status":"running","Health":{"Status":"healthy"}}}"#;
	const EXITED_3: &str = r#"{"State":{"Status":"exited","ExitCode":3}}"#;
	const EXITED_0: &str = r#"{"State":{"Status":"exited","ExitCode":0},"Config":{"Healthcheck":{"Test":["CMD","true"]}}}"#;
	const EXITED_7_STALE_HEALTHY: &str =
		r#"{"State":{"Status":"exited","ExitCode":7,"Health":{"Status":"healthy"}}}"#;

	/// A fake where every healthcheck run fails with a 500, and the inspect of
	/// `proj-web-1` answers `first` for its first `first_reads` reads and `later`
	/// after that.
	fn host(first_reads: usize, first: &'static str, later: &'static str) -> FakePodman {
		let reads = AtomicUsize::new(0);
		fake_podman::start(move |method, target| {
			if method == "GET" && target.contains("/containers/proj-web-1/healthcheck") {
				return (500, r#"{"message":"healthcheck run failed"}"#.to_string());
			}
			if method == "GET" && target.contains("/containers/proj-web-1/json") {
				let read = reads.fetch_add(1, Ordering::SeqCst);
				let json = if read < first_reads { first } else { later };
				return (200, json.to_string());
			}
			(404, r#"{"message":"not found"}"#.to_string())
		})
	}

	/// A fake where every healthcheck run fails with a 500, and the inspect of
	/// `proj-web-1` answers `first` once and then 404s, as if the container had
	/// been removed under the wait.
	fn host_then_gone(first: &'static str) -> FakePodman {
		let reads = AtomicUsize::new(0);
		fake_podman::start(move |method, target| {
			if method == "GET" && target.contains("/containers/proj-web-1/healthcheck") {
				return (500, r#"{"message":"healthcheck run failed"}"#.to_string());
			}
			if method == "GET" && target.contains("/containers/proj-web-1/json") {
				if reads.fetch_add(1, Ordering::SeqCst) == 0 {
					return (200, first.to_string());
				}
				return (404, r#"{"message":"no such container"}"#.to_string());
			}
			(404, r#"{"message":"not found"}"#.to_string())
		})
	}

	/// One service with a 100 ms healthcheck, so a wait that gives up ends in
	/// well under a second for `retries: 3`.
	fn web_file(retries: u32) -> crate::compose::types::ComposeFile {
		crate::parse_str(&format!(
            "services:\n  web:\n    image: x\n    healthcheck:\n      test: [\"CMD\", \"true\"]\n      interval: 100ms\n      retries: {retries}\n"
        ))
        .expect("the fixture parses")
	}

	fn engine(fake: &FakePodman) -> Engine {
		Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir())
	}

	/// (a) The run fails and the container has exited with code 3: the wait fails
	/// at once with that code. Without the fix the failed runs are ignored and the
	/// wait only ends as a timeout.
	#[tokio::test]
	async fn a_failed_run_on_an_exited_container_fails_the_wait() {
		let fake = host(1, STARTING, EXITED_3);

		let error = engine(&fake)
			.wait_services_healthy(&web_file(3), &[])
			.await
			.expect_err("an exited container must fail the wait");

		assert!(
			matches!(
				&error,
				ComposeError::WaitServiceExited { container, code }
					if container == "proj-web-1" && *code == 3
			),
			"the exit code must be reported, got {error:?}"
		);
	}

	/// (b) The run fails but the container is still running: the wait keeps
	/// polling and succeeds once it reports healthy.
	#[tokio::test]
	async fn a_failed_run_on_a_running_container_keeps_polling() {
		let fake = host(3, STARTING, HEALTHY);

		engine(&fake)
			.wait_services_healthy(&web_file(30), &[])
			.await
			.expect("the container becomes healthy and the wait succeeds");
	}

	/// (c) The run fails and the container exited with code 0: nothing changes,
	/// so the wait keeps polling and ends as the ordinary timeout.
	#[tokio::test]
	async fn a_failed_run_on_a_container_that_exited_zero_is_unchanged() {
		let fake = host(1, STARTING, EXITED_0);

		let error = engine(&fake)
			.wait_services_healthy(&web_file(3), &[])
			.await
			.expect_err("an exit code of 0 never satisfies a healthcheck wait");

		assert!(
			matches!(error, ComposeError::HealthCheckTimeout(_)),
			"exit 0 keeps the old timeout, got {error:?}"
		);
	}

	/// (d) The run fails and the state read after it 404s (the container is gone):
	/// the failed read is ignored, the wait keeps polling and ends as the ordinary
	/// timeout, never as a Podman error.
	#[tokio::test]
	async fn a_failed_run_then_a_vanished_container_times_out() {
		let fake = host_then_gone(STARTING);

		let error = engine(&fake)
			.wait_services_healthy(&web_file(3), &[])
			.await
			.expect_err("a container that never reports healthy must not pass the wait");

		assert!(
			matches!(
				&error,
				ComposeError::HealthCheckTimeout(name) if name == "proj-web-1"
			),
			"a vanished container keeps the old timeout, got {error:?}"
		);
	}

	/// (e) The run fails and the state says `exited` with code 7, even though the
	/// last recorded health is still `healthy`: the stale health must not end the
	/// wait as satisfied; the exit fails it with code 7.
	#[tokio::test]
	async fn a_failed_run_on_a_stale_healthy_exit_fails_with_its_code() {
		let fake = host(1, STARTING, EXITED_7_STALE_HEALTHY);

		let error = engine(&fake)
			.wait_services_healthy(&web_file(3), &[])
			.await
			.expect_err("an exit with code 7 must fail the wait, not report healthy");

		assert!(
			matches!(
				&error,
				ComposeError::WaitServiceExited { container, code }
					if container == "proj-web-1" && *code == 7
			),
			"the exit code 7 must be reported, got {error:?}"
		);
	}
}
