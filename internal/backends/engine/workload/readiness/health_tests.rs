use super::*;

fn inspect(json: &str) -> ContainerInspect {
	serde_json::from_str(json).expect("fixture parses")
}

/// A duration written as the compose file writes it, in nanoseconds.
fn nanos(text: &str) -> Option<i64> {
	crate::size::parse_duration_nanos(text)
}

// --- wait_healthy poll plan (#418) ---------------------------------------

#[test]
fn poll_plan_defaults_run_every_2s_and_budget_docker_defaults() {
	// No healthcheck timing set → 2s between runs, Docker's 30s × 3 retries (90s budget).
	assert_eq!(
		super::health_poll_plan(None, None, None, None),
		(Duration::from_secs(2), Duration::from_secs(90))
	);
}

#[test]
fn poll_plan_runs_at_the_compose_interval_and_budgets_the_effective_one() {
	// The image's 30s interval sets the budget (30s × 3), not the run cadence,
	// which stays at podup's 2s because the compose file sets no interval.
	assert_eq!(
		super::health_poll_plan(None, nanos("30s"), None, Some(3)),
		(Duration::from_secs(2), Duration::from_secs(90))
	);
	// A compose interval is both the cadence and the budget's interval.
	assert_eq!(
		super::health_poll_plan(nanos("10s"), nanos("10s"), None, None),
		(Duration::from_secs(10), Duration::from_secs(30))
	);
}

#[test]
fn poll_plan_uses_interval_and_honors_start_period() {
	// interval=10s, start_period=60s, retries=3 → run every 10s, budget
	// 3×10s + 60s.
	let (run, budget) = super::health_poll_plan(nanos("10s"), nanos("10s"), nanos("60s"), Some(3));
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
	let (run, _) = super::health_poll_plan(nanos("500ms"), nanos("500ms"), None, Some(5));
	assert_eq!(run, Duration::from_millis(500));
}

#[test]
fn poll_plan_floors_a_pathological_interval() {
	let (run, _) = super::health_poll_plan(nanos("1ms"), nanos("1ms"), None, Some(5));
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
fn running_oom_with_starting_healthcheck_stays_pending() {
	let info = inspect(
		r#"{"State":{"Status":"running","ExitCode":137,"OOMKilled":true,"Health":{"Status":"starting"}},"Config":{"Healthcheck":{"Test":["CMD","true"]}}}"#,
	);
	assert!(matches!(classify_health(&info), HealthVerdict::Pending));
}

#[test]
fn health_exited_nonzero_fails() {
	// A no-healthcheck service that crashed during the wait must fail, not be
	// reported satisfied (the `up --wait` masking bug).
	let info = inspect(r#"{"State":{"Status":"exited","ExitCode":7}}"#);
	assert!(matches!(
		classify_health(&info),
		HealthVerdict::Failed {
			code: 7,
			oom_killed: None
		}
	));
}

#[test]
fn an_earlier_health_does_not_hide_a_failed_exit() {
	// The health status is the last one the daemon recorded, and it is not
	// cleared when the container dies. A container that was healthy and then
	// exited with a failure still says "healthy", and reporting it as ready
	// masked the failure the wait exists to catch.
	let info =
		inspect(r#"{"State":{"Status":"exited","ExitCode":7,"Health":{"Status":"healthy"}}}"#);
	assert!(matches!(
		classify_health(&info),
		HealthVerdict::Failed {
			code: 7,
			oom_killed: None
		}
	));
}

#[test]
fn exited_oom_with_stale_healthy_state_fails_with_oom_details() {
	let info = inspect(
		r#"{"State":{"Status":"exited","ExitCode":137,"OOMKilled":true,"Health":{"Status":"healthy"}}}"#,
	);
	assert!(matches!(
		classify_health(&info),
		HealthVerdict::Failed {
			code: 137,
			oom_killed: Some(true)
		}
	));
}

#[test]
fn classify_health_preserves_oom_killed_on_exited_state() {
	for (state_field, expected) in [
		(r#""OOMKilled":true,"#, Some(true)),
		(r#""OOMKilled":false,"#, Some(false)),
		("", None),
	] {
		let json = format!(r#"{{"State":{{{state_field}"Status":"exited","ExitCode":137}}}}"#);
		let info = inspect(&json);
		assert!(matches!(
			classify_health(&info),
			HealthVerdict::Failed { code: 137, oom_killed } if oom_killed == expected
		));
	}
	let info = inspect(r#"{"State":{"Status":"exited","ExitCode":0,"OOMKilled":true}}"#);
	assert!(!matches!(
		classify_health(&info),
		HealthVerdict::Failed { .. }
	));
}

#[test]
fn exited_error_reports_memory_only_for_confirmed_oom() {
	let error = exited_error("proj-web-1", 137, Some(true), None);
	assert!(
		matches!(error, crate::error::ComposeError::WaitServiceOutOfMemory { ref container, code: 137, .. } if container == "proj-web-1")
	);
	for (code, oom_killed, limit) in [
		(137, Some(false), Some(536870912)),
		(137, None, None),
		(1, None, None),
	] {
		let error = exited_error("proj-web-1", code, oom_killed, limit);
		assert!(
			matches!(error, crate::error::ComposeError::WaitServiceExited { code: actual, .. } if actual == code)
		);
		assert!(!error.to_string().to_lowercase().contains("memory"));
	}
	let info = inspect(r#"{"State":{"Status":"exited","ExitCode":9,"OOMKilled":true}}"#);
	let error = exited_error(
		"proj-web-1",
		info.state
			.as_ref()
			.and_then(|state| state.exit_code)
			.unwrap(),
		info.state.as_ref().and_then(|state| state.oom_killed),
		memory_limit(&info),
	);
	assert!(matches!(
		error,
		crate::error::ComposeError::WaitServiceOutOfMemory {
			code: 9,
			limit: None,
			..
		}
	));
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
	let (run, budget) = super::health_poll_plan(
		nanos("9223372036s"),
		nanos("9223372036s"),
		nanos("1s"),
		Some(i64::from(u32::MAX)),
	);
	assert_eq!(run, Duration::from_nanos(9_223_372_036_000_000_000));
	assert_eq!(budget, Duration::MAX);
}

#[test]
fn a_retry_count_past_u32_saturates_instead_of_falling_back() {
	let plan = |retries| super::health_poll_plan(nanos("1s"), nanos("1s"), None, retries);
	let (_, largest) = plan(Some(i64::from(u32::MAX)));
	let (_, past) = plan(Some(4_294_967_296));
	assert!(past >= largest, "{past:?} is shorter than {largest:?}");
	assert!(
		past > Duration::from_secs(3),
		"the count fell back to the default: {past:?}"
	);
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
	const EXITED_137_OOM: &str = r#"{"State":{"Status":"exited","ExitCode":137,"OOMKilled":true},"HostConfig":{"Memory":536870912}}"#;
	const EXITED_137_OOM_WITH_LIMIT: &str = EXITED_137_OOM;
	const EXITED_137_OOM_WITHOUT_LIMIT: &str = r#"{"State":{"Status":"exited","ExitCode":137,"OOMKilled":true},"HostConfig":{"Memory":0}}"#;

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

	#[tokio::test]
	async fn an_oom_exit_returns_the_memory_error() {
		let fake = host(1, STARTING, EXITED_137_OOM_WITH_LIMIT);
		let error = engine(&fake)
			.wait_services_healthy(&web_file(3), &[])
			.await
			.expect_err("confirmed OOM must fail the wait");
		assert!(
			matches!(error, ComposeError::WaitServiceOutOfMemory { container, code: 137, limit: Some(536870912) } if container == "proj-web-1")
		);
	}

	#[tokio::test]
	async fn an_oom_without_a_memory_limit_omits_limit_text() {
		let fake = host(1, STARTING, EXITED_137_OOM_WITHOUT_LIMIT);
		let error = engine(&fake)
			.wait_services_healthy(&web_file(3), &[])
			.await
			.expect_err("confirmed OOM must fail the wait");
		assert!(matches!(
			error,
			ComposeError::WaitServiceOutOfMemory {
				code: 137,
				limit: None,
				..
			}
		));
		assert!(!error.to_string().contains("limit of"));
	}

	#[tokio::test]
	async fn already_exited_oom_skips_healthcheck_run() {
		let healthcheck_runs = std::sync::Arc::new(AtomicUsize::new(0));
		let run_counter = std::sync::Arc::clone(&healthcheck_runs);
		let fake = fake_podman::start(move |method, target| {
			if method == "GET" && target.contains("/containers/proj-web-1/healthcheck") {
				run_counter.fetch_add(1, Ordering::SeqCst);
				return (500, r#"{"message":"healthcheck run failed"}"#.to_string());
			}
			if method == "GET" && target.contains("/containers/proj-web-1/json") {
				return (200, EXITED_137_OOM.to_string());
			}
			(404, r#"{"message":"not found"}"#.to_string())
		});
		let error = engine(&fake)
			.wait_services_healthy(&web_file(3), &[])
			.await
			.expect_err("an already exited OOM container must fail immediately");
		assert!(matches!(
			error,
			ComposeError::WaitServiceOutOfMemory { container, code: 137, .. }
				if container == "proj-web-1"
		));
		assert_eq!(healthcheck_runs.load(Ordering::SeqCst), 0);
	}

	/// A fake whose healthcheck run answers 200 with `run`, and whose inspect
	/// answers `first` for the first read and `later` after that.
	fn host_answering_run(
		first: &'static str,
		later: &'static str,
		run: &'static str,
	) -> FakePodman {
		let reads = AtomicUsize::new(0);
		fake_podman::start(move |method, target| {
			if method == "GET" && target.contains("/containers/proj-web-1/healthcheck") {
				return (200, run.to_string());
			}
			if method == "GET" && target.contains("/containers/proj-web-1/json") {
				let read = reads.fetch_add(1, Ordering::SeqCst);
				return (200, if read == 0 { first } else { later }.to_string());
			}
			(404, r#"{"message":"not found"}"#.to_string())
		})
	}

	/// The status-read branch of the poll loop: the run answers `starting`, and
	/// the container then turns out to be OOM-killed. The wait fails with that
	/// cause at once, not as a timeout, and the limit is the one the container
	/// was created with.
	#[tokio::test]
	async fn an_oom_found_by_the_status_read_fails_the_wait_with_its_limit() {
		let fake = host_answering_run(
			STARTING,
			EXITED_137_OOM_WITH_LIMIT,
			r#"{"Status":"starting"}"#,
		);
		// No `interval:`, so the wait relies on the status reads alone.
		let file = crate::parse_str(
			"services:\n  web:\n    image: x\n    healthcheck:\n      test: [\"CMD\", \"true\"]\n      retries: 3\n",
		)
		.expect("the fixture parses");
		let error = engine(&fake)
			.wait_services_healthy(&file, &[])
			.await
			.expect_err("an OOM kill must fail the wait");
		assert!(
			matches!(
				error,
				ComposeError::WaitServiceOutOfMemory { ref container, code: 137, limit: Some(536870912) }
					if container == "proj-web-1"
			),
			"{error:?}"
		);
	}
}
