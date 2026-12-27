//! The budget of the health wait: the floor on the intervals it is built from,
//! the start period it adds, and a retry count of zero, which the engine reads
//! as unset.

use super::*;

const SECOND: i64 = 1_000_000_000;

/// The interval below the floor is raised to it for the budget as well as for
/// the probe cadence.
#[test]
fn a_budget_interval_below_the_floor_is_raised_to_it() {
	let (run, budget) = health_poll_plan(Some(1_000_000), Some(1_000_000), None, Some(2));
	assert_eq!(run, MIN_RUN_INTERVAL);
	assert_eq!(budget, MIN_RUN_INTERVAL * 2);
}

/// A retry count of zero is unset to the engine, which then makes the attempts
/// of its own default, so the wait gives the same budget as with no count.
#[test]
fn zero_retries_take_the_engine_default_of_three() {
	let (_, unset) = health_poll_plan(None, Some(SECOND), None, None);
	let (_, zero) = health_poll_plan(None, Some(SECOND), None, Some(0));
	assert_eq!(zero, unset);
	assert_eq!(zero, std::time::Duration::from_secs(3));
}

/// A healthcheck with `retries: 0` and a short interval passes on its first run,
/// as the engine would have it pass with its own count.
#[cfg(unix)]
#[tokio::test]
async fn a_healthcheck_with_zero_retries_passes_on_its_first_run() {
	use crate::engine::fake_podman;
	let fake = fake_podman::start(|method, target| {
		if method == "GET" && target.contains("/containers/proj-web-1/healthcheck") {
			(200, r#"{"Status":"healthy"}"#.to_string())
		} else if method == "GET" && target.contains("/containers/proj-web-1/json") {
			(
				200,
				r#"{"State":{"Status":"running","Health":{"Status":"starting"}},"Config":{"Healthcheck":{"Test":["CMD","true"]}}}"#
					.to_string(),
			)
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let engine =
		crate::engine::Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let file = crate::parse_str(
		"services:\n  web:\n    image: x\n    healthcheck:\n      test: [\"CMD\", \"true\"]\n      interval: 100ms\n      retries: 0\n",
	)
	.expect("the fixture parses");
	engine
		.wait_healthy("proj-web-1", &file.services["web"], None)
		.await
		.expect("the first run is healthy");
}

/// A negative count or interval is unset, as a zero is: the plan is the run cadence
/// of the file's absent interval (2 s) and Docker's 30 s interval with three
/// retries (90 s), with no start period, not a duration near the largest one.
#[test]
fn a_negative_interval_start_period_and_retry_count_are_unset() {
	let plan = health_poll_plan(Some(-1), Some(-1), None, Some(-1));
	assert_eq!(
		plan,
		(
			std::time::Duration::from_secs(2),
			std::time::Duration::from_secs(90)
		)
	);
}
