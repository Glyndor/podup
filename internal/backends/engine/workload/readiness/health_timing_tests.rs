//! The timing a wait works from when the compose file sets some of it: the
//! container's own healthcheck fills what the file leaves out, and Docker's
//! defaults fill the rest. The fake engine is driven on a paused clock, so the
//! budget can be read as elapsed time without the test taking that long.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use crate::engine::fake_podman::{self, FakePodman};
use crate::engine::Engine;
use crate::error::ComposeError;

/// A container whose image declares a 10 s interval and two retries, and that
/// is not healthy yet.
const IMAGE_TIMING: &str = r#"{"State":{"Status":"running","Health":{"Status":"starting"}},"Config":{"Healthcheck":{"Test":["CMD","true"],"Interval":10000000000,"Retries":2}}}"#;

/// A container whose healthcheck sets a test and nothing else, and that is not
/// healthy yet.
const BARE_HEALTHCHECK: &str = r#"{"State":{"Status":"running","Health":{"Status":"starting"}},"Config":{"Healthcheck":{"Test":["CMD","true"]}}}"#;

/// A fake where the inspect of `proj-web-1` answers `inspect`, and the healthcheck
/// runs report `starting` until the run numbered `healthy_from`, from which on
/// they report `healthy`.
fn host_healthy_from(inspect: &'static str, healthy_from: usize) -> FakePodman {
	let runs = AtomicUsize::new(0);
	fake_podman::start(move |method, target| {
		if method == "GET" && target.contains("/containers/proj-web-1/healthcheck") {
			let run = runs.fetch_add(1, Ordering::SeqCst) + 1;
			let status = if run >= healthy_from {
				"healthy"
			} else {
				"starting"
			};
			return (200, format!(r#"{{"Status":"{status}"}}"#));
		}
		if method == "GET" && target.contains("/containers/proj-web-1/json") {
			return (200, inspect.to_string());
		}
		(404, r#"{"message":"not found"}"#.to_string())
	})
}

/// A fake whose healthcheck runs never report healthy, so a wait can only end on
/// its budget.
fn host(inspect: &'static str) -> FakePodman {
	host_healthy_from(inspect, usize::MAX)
}

/// Wait for `web` on `host` and return how long on the paused clock the wait ran
/// before it gave up.
async fn time_to_give_up(fake: &FakePodman, compose: &str) -> Duration {
	let file = crate::parse_str(compose).expect("the fixture parses");
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let started = tokio::time::Instant::now();
	let error = engine
		.wait_services_healthy(&file, &[])
		.await
		.expect_err("a container that never reports healthy must not pass the wait");
	assert!(
		matches!(&error, ComposeError::HealthCheckTimeout(name) if name == "proj-web-1"),
		"expected the health timeout, got {error:?}"
	);
	started.elapsed()
}

/// Wait for `web` on `fake` and return how long on the paused clock the wait ran
/// before the container reported healthy.
async fn time_to_healthy(fake: &FakePodman, compose: &str) -> Duration {
	let file = crate::parse_str(compose).expect("the fixture parses");
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let started = tokio::time::Instant::now();
	engine
		.wait_services_healthy(&file, &[])
		.await
		.expect("a container that reports healthy passes the wait");
	started.elapsed()
}

/// The compose file sets no healthcheck, so the image's 10 s interval and two
/// retries are the budget: 20 s. Podup's own fallback, 30 s and three retries,
/// would give 90 s.
#[tokio::test(start_paused = true)]
async fn the_image_healthcheck_sets_the_budget_when_compose_sets_none() {
	let fake = host(IMAGE_TIMING);
	let elapsed = time_to_give_up(&fake, "services:\n  web:\n    image: x\n").await;
	assert!(
		elapsed >= Duration::from_secs(20) && elapsed < Duration::from_secs(25),
		"gave up after {elapsed:?}, not after 2 retries of 10 s"
	);
}

/// `retries` set in the compose file with no interval anywhere: the interval is
/// Docker's 30 s, so five retries are 150 s.
#[tokio::test(start_paused = true)]
async fn retries_alone_in_compose_take_docker_s_interval() {
	let fake = host(BARE_HEALTHCHECK);
	let elapsed = time_to_give_up(
		&fake,
		"services:\n  web:\n    image: x\n    healthcheck:\n      test: [\"CMD\", \"true\"]\n      retries: 5\n",
	)
	.await;
	assert!(
		elapsed >= Duration::from_secs(150),
		"gave up after {elapsed:?}, before 5 retries of 30 s"
	);
}

/// The compose file's own interval and retries still decide the budget when
/// the image says otherwise: 1 s and three retries are 3 s, whatever the image
/// declares.
#[tokio::test(start_paused = true)]
async fn the_compose_file_still_wins_over_the_image() {
	let fake = host(IMAGE_TIMING);
	let elapsed = time_to_give_up(
		&fake,
		"services:\n  web:\n    image: x\n    healthcheck:\n      test: [\"CMD\", \"true\"]\n      interval: 1s\n      retries: 3\n",
	)
	.await;
	assert!(
		elapsed >= Duration::from_secs(3) && elapsed < Duration::from_secs(30),
		"gave up after {elapsed:?}, not after 3 retries of 1 s"
	);
}

/// A compose `interval` with no `retries` takes Docker's three retries, so the
/// budget is three 2 s intervals. The fake reports healthy only from the sixth
/// run, ten seconds in, so the wait gives up at six seconds.
#[tokio::test(start_paused = true)]
async fn an_interval_without_retries_budgets_three_intervals() {
	let fake = host_healthy_from(BARE_HEALTHCHECK, 6);
	let elapsed = time_to_give_up(
		&fake,
		"services:\n  web:\n    image: x\n    healthcheck:\n      test: [\"CMD\", \"true\"]\n      interval: 2s\n",
	)
	.await;
	assert!(
		elapsed >= Duration::from_secs(6) && elapsed < Duration::from_secs(10),
		"gave up after {elapsed:?}, not after three 2 s intervals"
	);
}

/// No interval is set in the compose file or the image, so the healthcheck runs
/// every 2 s and not at Docker's 30 s: a service that reports healthy at the
/// second run is seen at about two seconds.
#[tokio::test(start_paused = true)]
async fn a_healthcheck_with_no_interval_is_run_every_2_seconds() {
	let fake = host_healthy_from(BARE_HEALTHCHECK, 2);
	let elapsed = time_to_healthy(&fake, "services:\n  web:\n    image: x\n").await;
	assert!(
		elapsed < Duration::from_secs(10),
		"healthy was seen after {elapsed:?}, not at the second 2 s run"
	);
}

/// A compose `retries: 0` is unset, so the image's own count of ten applies,
/// as it does with no `retries` line: at the compose interval of 1 s the budget
/// is ten seconds, not Docker's three.
#[tokio::test(start_paused = true)]
async fn a_zero_retry_count_in_compose_takes_the_image_count() {
	const IMAGE_TEN_RETRIES: &str = r#"{"State":{"Status":"running","Health":{"Status":"starting"}},"Config":{"Healthcheck":{"Test":["CMD","true"],"Interval":1000000000,"Retries":10}}}"#;
	let fake = host(IMAGE_TEN_RETRIES);
	let elapsed = time_to_give_up(
		&fake,
		"services:\n  web:\n    image: x\n    healthcheck:\n      test: [\"CMD\", \"true\"]\n      interval: 1s\n      retries: 0\n",
	)
	.await;
	assert!(
		elapsed >= Duration::from_secs(10) && elapsed < Duration::from_secs(20),
		"gave up after {elapsed:?}, not after the image's ten retries of 1 s"
	);
}

/// The image's 10 s interval with no retries of its own: the compose file's five
/// retries are multiplied by that interval.
const IMAGE_INTERVAL_ONLY: &str = r#"{"State":{"Status":"running","Health":{"Status":"starting"}},"Config":{"Healthcheck":{"Test":["CMD","true"],"Interval":10000000000}}}"#;

/// A compose `retries: 0` is unset, so the image's two retries of its 10 s interval
/// are the budget: 20 s, not Docker's three retries.
#[tokio::test(start_paused = true)]
async fn a_zero_retry_count_in_compose_takes_the_image_retries_at_its_interval() {
	let fake = host(IMAGE_TIMING);
	let elapsed = time_to_give_up(
		&fake,
		"services:\n  web:\n    image: x\n    healthcheck:\n      test: [\"CMD\", \"true\"]\n      retries: 0\n",
	)
	.await;
	assert!(
		elapsed >= Duration::from_secs(20) && elapsed < Duration::from_secs(25),
		"gave up after {elapsed:?}, not after the image's two retries of 10 s"
	);
}

/// The image's 10 s interval times the compose file's five retries: 50 s.
#[tokio::test(start_paused = true)]
async fn the_image_interval_is_multiplied_by_the_compose_retries() {
	let fake = host(IMAGE_INTERVAL_ONLY);
	let elapsed = time_to_give_up(
		&fake,
		"services:\n  web:\n    image: x\n    healthcheck:\n      test: [\"CMD\", \"true\"]\n      retries: 5\n",
	)
	.await;
	assert!(
		elapsed >= Duration::from_secs(50) && elapsed < Duration::from_secs(60),
		"gave up after {elapsed:?}, not after five intervals of 10 s"
	);
}

/// The compose file's 1 s interval times the image's two retries: 2 s, not the 3 s
/// of Docker's default count.
#[tokio::test(start_paused = true)]
async fn the_compose_interval_is_multiplied_by_the_image_retries() {
	let fake = host(IMAGE_TIMING);
	let elapsed = time_to_give_up(
		&fake,
		"services:\n  web:\n    image: x\n    healthcheck:\n      test: [\"CMD\", \"true\"]\n      interval: 1s\n",
	)
	.await;
	assert!(
		elapsed >= Duration::from_secs(2) && elapsed < Duration::from_secs(3),
		"gave up after {elapsed:?}, not after the image's two retries of 1 s"
	);
}

/// The start period of the compose file is added to the budget: two retries of
/// 1 s and a 5 s start period give 7 s, not the 2 s of the retries alone.
#[tokio::test(start_paused = true)]
async fn the_compose_start_period_is_added_to_the_budget() {
	let fake = host(BARE_HEALTHCHECK);
	let elapsed = time_to_give_up(
		&fake,
		"services:\n  web:\n    image: x\n    healthcheck:\n      test: [\"CMD\", \"true\"]\n      interval: 1s\n      retries: 2\n      start_period: 5s\n",
	)
	.await;
	assert!(
		elapsed >= Duration::from_secs(7) && elapsed < Duration::from_secs(9),
		"gave up after {elapsed:?}, not after 2 retries of 1 s and a 5 s start period"
	);
}
