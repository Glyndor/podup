//! `up` restarts the kept replicas of the dependents of a service it replaced
//! (`depends_on.<dep>.restart: true`), as `restart` cascades. These tests drive
//! `up` against the recording fake: the fake answers the container list with
//! the state the test sets, so each replica can be a replaced, created, kept,
//! stopped or one-off container, and every request is recorded.

use super::super::restart_fixtures::*;
use crate::engine::Engine;
use std::sync::Mutex;

#[tokio::test]
async fn replaced_and_kept_replicas_restart_only_the_kept_one() {
	let base = tempfile::tempdir().expect("tempdir");
	let hashes = first_up(&compose(), base.path()).await;
	let listing = Listing::new(Mutex::new("[]".to_string()));
	set(&listing, fpm_replaced_web(&hashes, Some(STALE), None));
	let fake = host(listing);

	Engine::with_base_dir(fake.client(), "proj".into(), base.path().to_path_buf())
		.up(&compose())
		.await
		.expect("up must succeed");

	assert!(
		!restarts_of(&fake, "proj-web-2").is_empty(),
		"the kept web-2 still points at the replaced fpm and must restart: {:?}",
		writes(&fake)
	);
	assert!(
		restarts_of(&fake, "proj-web-1").is_empty(),
		"web-1 was replaced by this run and must not restart"
	);
	assert!(
		restarts_of(&fake, "proj-fpm-1").is_empty(),
		"the cause is not restarted"
	);
}

#[tokio::test]
async fn created_and_kept_replicas_restart_only_the_kept_one() {
	let base = tempfile::tempdir().expect("tempdir");
	let hashes = first_up(&compose(), base.path()).await;
	let listing = Listing::new(Mutex::new("[]".to_string()));
	// web-2 does not exist, so a scale-up creates it; web-1 is kept.
	set(
		&listing,
		vec![
			entry("proj-fpm-1", "fpm", STALE, "running", false),
			entry("proj-web-1", "web", &hashes["proj-web-1"], "running", false),
		],
	);
	let fake = host(listing);

	Engine::with_base_dir(fake.client(), "proj".into(), base.path().to_path_buf())
		.up(&compose())
		.await
		.expect("up must succeed");

	assert!(
		!restarts_of(&fake, "proj-web-1").is_empty(),
		"the kept web-1 must restart: {:?}",
		writes(&fake)
	);
	assert!(
		restarts_of(&fake, "proj-web-2").is_empty(),
		"web-2 was created in this run and must not restart"
	);
}

#[tokio::test]
async fn up_no_recreate_over_a_stale_dependency_restarts_no_dependent() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(
		"services:\n  fpm:\n    image: alpine:latest\n    pull_policy: never\n  web:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      fpm:\n        condition: service_started\n        restart: true\n",
	)
	.expect("parse");
	let hashes = first_up(&file, base.path()).await;
	let listing = Listing::new(Mutex::new("[]".to_string()));
	set(
		&listing,
		vec![
			entry("proj-fpm-1", "fpm", STALE, "running", false),
			entry("proj-web-1", "web", &hashes["proj-web-1"], "running", false),
		],
	);
	let fake = host(listing);

	Engine::with_base_dir(fake.client(), "proj".into(), base.path().to_path_buf())
		.up_with_options(&file, false, &[], &[], true, false, false, false)
		.await
		.expect("up --no-recreate must succeed");

	assert!(
		restarts_of(&fake, "proj-web-1").is_empty(),
		"the stale dependency was kept, so nothing is replaced and nothing restarts: {:?}",
		writes(&fake)
	);
}

#[tokio::test]
async fn two_dependents_of_one_replaced_cause_each_get_one_restart() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(
		"services:\n  fpm:\n    image: alpine:latest\n    pull_policy: never\n  web:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      fpm:\n        condition: service_started\n        restart: true\n  worker:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      fpm:\n        condition: service_started\n        restart: true\n",
	)
	.expect("parse");
	let hashes = first_up(&file, base.path()).await;
	let listing = Listing::new(Mutex::new("[]".to_string()));
	set(
		&listing,
		vec![
			entry("proj-fpm-1", "fpm", STALE, "running", false),
			entry("proj-web-1", "web", &hashes["proj-web-1"], "running", false),
			entry(
				"proj-worker-1",
				"worker",
				&hashes["proj-worker-1"],
				"running",
				false,
			),
		],
	);
	let fake = host(listing);

	Engine::with_base_dir(fake.client(), "proj".into(), base.path().to_path_buf())
		.up(&file)
		.await
		.expect("up must succeed");

	assert_eq!(
		restarts_of(&fake, "proj-web-1").len(),
		1,
		"web restarts once: {:?}",
		writes(&fake)
	);
	assert_eq!(
		restarts_of(&fake, "proj-worker-1").len(),
		1,
		"worker restarts once: {:?}",
		writes(&fake)
	);
}

#[tokio::test]
async fn a_dependent_behind_an_inactive_profile_is_not_restarted_by_up() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(
		"services:\n  fpm:\n    image: alpine:latest\n    pull_policy: never\n  web:\n    image: alpine:latest\n    pull_policy: never\n    profiles: [debug]\n    depends_on:\n      fpm:\n        condition: service_started\n        restart: true\n",
	)
	.expect("parse");
	let listing = Listing::new(Mutex::new("[]".to_string()));
	set(
		&listing,
		vec![
			entry("proj-fpm-1", "fpm", STALE, "running", false),
			entry("proj-web-1", "web", "x", "running", false),
		],
	);
	let fake = host(listing);

	Engine::with_base_dir(fake.client(), "proj".into(), base.path().to_path_buf())
		.up(&file)
		.await
		.expect("up must succeed");

	assert!(
		restarts_of(&fake, "proj-web-1").is_empty(),
		"web is not enabled in this up, so it is not managed by it: {:?}",
		writes(&fake)
	);
}

#[tokio::test]
async fn the_cascade_runs_the_dependents_pre_stop_hook_before_its_restart() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(
		"services:\n  fpm:\n    image: alpine:latest\n    pull_policy: never\n  web:\n    image: alpine:latest\n    pull_policy: never\n    pre_stop:\n      - command: echo bye\n    depends_on:\n      fpm:\n        condition: service_started\n        restart: true\n",
	)
	.expect("parse");
	let hashes = first_up(&file, base.path()).await;
	let listing = Listing::new(Mutex::new("[]".to_string()));
	set(
		&listing,
		vec![
			entry("proj-fpm-1", "fpm", STALE, "running", false),
			entry("proj-web-1", "web", &hashes["proj-web-1"], "running", false),
		],
	);
	let fake = host(listing);

	Engine::with_base_dir(fake.client(), "proj".into(), base.path().to_path_buf())
		.up(&file)
		.await
		.expect("up must succeed");

	let requests = fake.requests.lock().unwrap().clone();
	let hook = requests
		.iter()
		.position(|r| r.contains("/containers/proj-web-1/exec"))
		.expect("the hook ran in web-1");
	let restart = requests
		.iter()
		.position(|r| r.contains("/containers/proj-web-1/restart"))
		.expect("web-1 restarted");
	assert!(hook < restart, "hook first, then the restart: {requests:?}");
}

#[tokio::test]
async fn dependent_outside_the_targets_restarts_all_its_running_replicas() {
	let base = tempfile::tempdir().expect("tempdir");
	let hashes = first_up(&compose(), base.path()).await;
	let listing = Listing::new(Mutex::new("[]".to_string()));
	set(&listing, fpm_replaced_web(&hashes, None, None));
	let fake = host(listing);

	Engine::with_base_dir(fake.client(), "proj".into(), base.path().to_path_buf())
		.up_with_options(
			&compose(),
			false,
			&[],
			&["fpm".into()],
			false,
			false,
			false,
			false,
		)
		.await
		.expect("up fpm must succeed");

	assert!(
		!restarts_of(&fake, "proj-web-1").is_empty(),
		"web-1 restarts"
	);
	assert!(
		!restarts_of(&fake, "proj-web-2").is_empty(),
		"web-2 restarts"
	);
}

#[tokio::test]
async fn create_does_not_restart_anything() {
	let base = tempfile::tempdir().expect("tempdir");
	let hashes = first_up(&compose(), base.path()).await;
	let listing = Listing::new(Mutex::new("[]".to_string()));
	set(&listing, fpm_replaced_web(&hashes, None, None));
	let fake = host(listing);

	Engine::with_base_dir(fake.client(), "proj".into(), base.path().to_path_buf())
		.create_with_options(&compose(), &[], &[], false, false, false)
		.await
		.expect("create must succeed");

	let restarts: Vec<String> = writes(&fake)
		.into_iter()
		.filter(|r| r.contains("/restart"))
		.collect();
	assert!(restarts.is_empty(), "create must not restart: {restarts:?}");
}

#[tokio::test]
async fn no_deps_through_up_restarts_no_dependent() {
	let base = tempfile::tempdir().expect("tempdir");
	let hashes = first_up(&compose(), base.path()).await;
	let listing = Listing::new(Mutex::new("[]".to_string()));
	set(&listing, fpm_replaced_web(&hashes, None, None));
	let fake = host(listing);

	Engine::with_base_dir(fake.client(), "proj".into(), base.path().to_path_buf())
		.up_with_options(
			&compose(),
			false,
			&[],
			&["fpm".into()],
			false,
			false,
			true,
			false,
		)
		.await
		.expect("up --no-deps must succeed");

	let restarts: Vec<String> = writes(&fake)
		.into_iter()
		.filter(|r| r.contains("/restart"))
		.collect();
	assert!(
		restarts.is_empty(),
		"--no-deps must not cascade: {restarts:?}"
	);
}

#[tokio::test]
async fn a_one_off_run_container_is_not_a_restart_candidate() {
	let base = tempfile::tempdir().expect("tempdir");
	let hashes = first_up(&compose(), base.path()).await;
	let listing = Listing::new(Mutex::new("[]".to_string()));
	set(
		&listing,
		vec![
			entry("proj-fpm-1", "fpm", STALE, "running", false),
			entry(
				"proj-web-run-7",
				"web",
				&hashes["proj-web-1"],
				"running",
				true,
			),
		],
	);
	let fake = host(listing);

	Engine::with_base_dir(fake.client(), "proj".into(), base.path().to_path_buf())
		.up(&compose())
		.await
		.expect("up must succeed");

	assert!(
		restarts_of(&fake, "proj-web-run-7").is_empty(),
		"a one-off is never restarted"
	);
	let restarts: Vec<String> = writes(&fake)
		.into_iter()
		.filter(|r| r.contains("/restart"))
		.collect();
	assert!(
		restarts.is_empty(),
		"no running replica of web: {restarts:?}"
	);
}

#[tokio::test]
async fn an_exited_dependent_is_not_restarted() {
	let base = tempfile::tempdir().expect("tempdir");
	let hashes = first_up(&compose(), base.path()).await;
	let listing = Listing::new(Mutex::new("[]".to_string()));
	set(
		&listing,
		vec![
			entry("proj-fpm-1", "fpm", STALE, "running", false),
			entry("proj-web-1", "web", &hashes["proj-web-1"], "exited", false),
			entry("proj-web-2", "web", &hashes["proj-web-2"], "exited", false),
		],
	);
	let fake = host(listing);

	Engine::with_base_dir(fake.client(), "proj".into(), base.path().to_path_buf())
		.up(&compose())
		.await
		.expect("up must succeed");

	let restarts: Vec<String> = writes(&fake)
		.into_iter()
		.filter(|r| r.contains("/restart"))
		.collect();
	assert!(
		restarts.is_empty(),
		"exited replicas are not restarted: {restarts:?}"
	);
}

#[tokio::test]
async fn a_dry_run_up_sends_no_restart_request() {
	let base = tempfile::tempdir().expect("tempdir");
	let hashes = first_up(&compose(), base.path()).await;
	let listing = Listing::new(Mutex::new("[]".to_string()));
	set(&listing, fpm_replaced_web(&hashes, None, None));
	let fake = host(listing);

	let _ = Engine::with_base_dir(
		fake.client().with_dry_run(true),
		"proj".into(),
		base.path().to_path_buf(),
	)
	.up(&compose())
	.await;

	let restarts: Vec<String> = writes(&fake)
		.into_iter()
		.filter(|r| r.contains("/restart"))
		.collect();
	assert!(
		restarts.is_empty(),
		"a dry run must send no restart: {restarts:?}"
	);
}

#[tokio::test]
async fn a_failed_cascade_restart_fails_up_and_leaves_its_row_open() {
	use crate::ui::progress::capture::Capture;

	let base = tempfile::tempdir().expect("tempdir");
	let hashes = first_up(&compose(), base.path()).await;
	let listing = Listing::new(Mutex::new("[]".to_string()));
	set(&listing, fpm_replaced_web(&hashes, None, None));
	let fake = host_refusing_restart_of(listing, "proj-web-2");
	let capture = Capture::start();

	let result = Engine::with_base_dir(fake.client(), "proj".into(), base.path().to_path_buf())
		.up(&compose())
		.await;

	match result {
		Err(crate::error::ComposeError::Podman(e)) => {
			assert!(e.is_status(500), "web-2's 500 is returned: {e:?}");
		}
		other => panic!("up must return the cascade's 500, got {other:?}"),
	}
	let verbs = capture.verbs();
	assert!(
		!verbs
			.iter()
			.any(|(_, n, v)| n == "proj-web-2" && v.starts_with("Restarted")),
		"the failed row must never close as restarted: {verbs:?}"
	);
	let sent = writes(&fake);
	let dependency_started = sent
		.iter()
		.position(|r| r.contains("/containers/proj-fpm-1/start"))
		.expect("the dependency is started");
	let dependent_restarted = sent
		.iter()
		.position(|r| r.contains("/containers/proj-web-2/restart"))
		.expect("the dependent's restart is sent");
	assert!(
		dependency_started < dependent_restarted,
		"the dependency starts before its dependent restarts: {sent:?}"
	);
}
