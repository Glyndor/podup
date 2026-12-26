//! A replacement is recorded when its container is replaced, so a failed run
//! still knows it even when a sibling's failure cancels the service's future.
//! The same run with `create` (start off) restarts nothing on its failure path.

use super::super::post_start_daemon::{until_signalled, Hook, Local};
use super::super::restart_fixtures::{entry, STALE};
use super::super::restart_fixtures::{Rejection, Reply};
use super::up_failed_dependent_kept::FPM_WEB;
use crate::engine::Engine;
use std::future::Future;
use std::path::Path;
use std::pin::{pin, Pin};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Notify;

/// `web` runs a `post_start` hook; `other` starts on its own and its start is
/// refused; `api` restarts with `web`.
const WEB_OTHER_API: &str = "services:\n  web:\n    image: alpine:latest\n    pull_policy: never\n    post_start:\n      - command: check\n  other:\n    image: alpine:latest\n    pull_policy: never\n  api:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      web:\n        condition: service_started\n        restart: true\n";

/// `worker` starts after `web`, and its create is refused. `api` restarts with `web`.
const WEB_WORKER_API: &str = "services:\n  web:\n    image: alpine:latest\n    pull_policy: never\n  worker:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      web:\n        condition: service_started\n  api:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      web:\n        condition: service_started\n        restart: true\n";

/// Drives `operation` to its end, yielding so the daemon's I/O runs.
async fn settle<F: Future>(operation: &mut Pin<&mut F>) -> F::Output {
	let begun = Instant::now();
	loop {
		tokio::select! {
			biased;
			output = operation.as_mut() => return output,
			() = tokio::task::yield_now() => {}
		}
		assert!(
			begun.elapsed() < Duration::from_secs(1),
			"the operation did not end"
		);
	}
}

/// The config hashes of a first `up` of `yaml` over an empty daemon.
pub(in crate::backends::engine::lifecycle::up::tests::restart) async fn first_hashes(
	yaml: &str,
	base: &std::path::Path,
) -> std::collections::HashMap<String, String> {
	let file = crate::parse_str(yaml).expect("parse");
	let first = Local::with(vec![Hook::Clean], "[]", None, None);
	Engine::with_base_dir(first.client(), "proj".into(), base.to_path_buf())
		.up(&file)
		.await
		.expect("the first up succeeds");
	first.created_hashes()
}

fn listing(entries: Vec<serde_json::Value>) -> String {
	serde_json::Value::Array(entries).to_string()
}

#[tokio::test(start_paused = true)]
async fn replacement_of_a_cancelled_service_still_restarts_its_dependents() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(WEB_OTHER_API).expect("parse");
	let hashes = first_hashes(WEB_OTHER_API, base.path()).await;

	// web is stale, so it is replaced. other's start is refused only once the gate
	// is notified, and the test notifies it only after web's hook has begun, so web
	// is still in its post_start when the sibling fails.
	let gate = Arc::new(Notify::new());
	let current = listing(vec![
		entry("proj-web-1", "web", STALE, "running", false),
		entry("proj-api-1", "api", &hashes["proj-api-1"], "running", false),
	]);
	let local = Local::with(
		vec![Hook::Hang],
		&current,
		None,
		Some(("proj-other-1", gate.clone())),
	);
	let engine = Engine::with_base_dir(local.client(), "proj".into(), base.path().to_path_buf());
	let mut op = pin!(engine.up(&file));
	until_signalled(&local.started(1), &mut op).await;
	gate.notify_one();

	let err = settle(&mut op)
		.await
		.expect_err("other's refused start fails up");
	assert!(err.to_string().contains("start refused"), "{err}");
	assert_eq!(
		local.count("/containers/proj-api-1/restart"),
		1,
		"api restarts once for the web that was replaced"
	);
}

#[tokio::test(start_paused = true)]
async fn a_kept_service_is_not_recorded_as_replaced() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(WEB_OTHER_API).expect("parse");
	let hashes = first_hashes(WEB_OTHER_API, base.path()).await;

	// web runs at the hash the file gives it: nothing is replaced, so nothing restarts.
	let gate = Arc::new(Notify::new());
	gate.notify_one();
	let current = listing(vec![
		entry("proj-web-1", "web", &hashes["proj-web-1"], "running", false),
		entry("proj-api-1", "api", &hashes["proj-api-1"], "running", false),
	]);
	let local = Local::with(
		vec![Hook::Clean],
		&current,
		None,
		Some(("proj-other-1", gate)),
	);
	let engine = Engine::with_base_dir(local.client(), "proj".into(), base.path().to_path_buf());
	let mut op = pin!(engine.up(&file));
	let err = settle(&mut op)
		.await
		.expect_err("other's refused start fails up");
	assert!(err.to_string().contains("start refused"), "{err}");
	assert_eq!(
		local.count("/restart"),
		0,
		"no service was replaced: {}",
		local.count("/restart")
	);
}

#[tokio::test(start_paused = true)]
async fn create_with_a_failing_start_sends_no_restart() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(WEB_WORKER_API).expect("parse");
	let hashes = first_hashes(WEB_WORKER_API, base.path()).await;

	// web is stale and replaced; worker starts after web and its create is refused.
	// `create` never starts anything, so the failure path must send no restart.
	let current = listing(vec![
		entry("proj-web-1", "web", STALE, "running", false),
		entry("proj-api-1", "api", &hashes["proj-api-1"], "running", false),
	]);
	let local = Local::with(vec![], &current, Some("proj-worker-1"), None);
	let engine = Engine::with_base_dir(local.client(), "proj".into(), base.path().to_path_buf());
	let mut op = pin!(engine.create_with_options(&file, &[], &[], false, false, false));
	let err = settle(&mut op)
		.await
		.expect_err("worker's refused create fails create");
	assert!(err.to_string().contains("create refused"), "{err}");
	assert!(
		local.bodied("proj-web-1"),
		"web's replacement was issued before the failure"
	);
	assert_eq!(local.count("/restart"), 0, "create sends no restart");
}

/// The state of one replica's old container before the run.
#[derive(Clone, Copy, Debug)]
enum Old {
	/// No container under the name.
	Absent,
	/// Present with a config hash that differs: the run replaces it.
	Stale,
	/// Present and current: the run keeps it and issues no request for it.
	Current,
}

/// What the daemon does to the removal of the old container.
#[derive(Clone, Copy, Debug)]
enum Removal {
	Accepted,
	Refused,
	/// Removed, then no answer.
	SilentDeleted,
	/// Not removed, then no answer.
	SilentKept,
}

/// What the daemon does to the create of the replica.
#[derive(Clone, Copy, Debug)]
enum Create {
	/// Created, answered with the new id.
	Id,
	Refused,
	/// Created, answered 201 without an id.
	NoId,
	/// Created, then no answer.
	SilentCreated,
	/// Not created, then no answer.
	SilentNotCreated,
}

/// The combinations the daemon can produce. An absent container has no removal to
/// issue. A stale one is replaced in the order create, stop, removal, rename: the
/// replacement is created under the staging name first. A refused or silent removal
/// leaves the old container in place, so no rename follows it. A current one is kept:
/// no removal and no create. A cancellation between the removal and the create is not
/// driven: the fixture cannot cancel the engine's own future.
fn rows() -> Vec<(Old, Option<Removal>, Option<Create>)> {
	let creates = [
		Create::Id,
		Create::Refused,
		Create::NoId,
		Create::SilentCreated,
		Create::SilentNotCreated,
	];
	let mut out = Vec::new();
	for create in creates {
		out.push((Old::Absent, None, Some(create)));
	}
	for removal in [Removal::Accepted, Removal::SilentDeleted] {
		for create in creates {
			out.push((Old::Stale, Some(removal), Some(create)));
		}
	}
	for removal in [Removal::Refused, Removal::SilentKept] {
		for create in [Create::Id, Create::Refused, Create::SilentNotCreated] {
			out.push((Old::Stale, Some(removal), Some(create)));
		}
	}
	out.push((Old::Current, None, None));
	out
}

/// Runs one row: `fpm` is stale, so it is replaced, and `web` requires it.
async fn run_row(
	base: &Path,
	old: Old,
	removal: Option<Removal>,
	create: Option<Create>,
) -> (Local, Result<(), crate::error::ComposeError>) {
	let hashes = first_hashes(FPM_WEB, base).await;
	let mut listed = vec![entry("proj-fpm-1", "fpm", STALE, "running", false)];
	match old {
		Old::Absent => {}
		Old::Stale => listed.push(entry("proj-web-1", "web", STALE, "running", false)),
		Old::Current => listed.push(entry(
			"proj-web-1",
			"web",
			&hashes["proj-web-1"],
			"running",
			false,
		)),
	}
	let mut rejections = Vec::new();
	// The stop of the old container and the rename of the replacement are answered as
	// podman answers them, so each row runs the order create, stop, removal, rename.
	rejections.push(Rejection::new(
		"POST",
		"/containers/proj-web-1/stop",
		"",
		Reply::Status(204, ""),
		false,
	));
	rejections.push(Rejection::new(
		"POST",
		"/containers/proj-web-1-podup-new/rename",
		"",
		Reply::Status(204, ""),
		true,
	));
	match removal {
		None | Some(Removal::Accepted) => {}
		Some(Removal::Refused) => rejections.push(Rejection::new(
			"DELETE",
			"/containers/proj-web-1",
			"",
			Reply::Status(500, r#"{"message":"delete refused"}"#),
			false,
		)),
		Some(Removal::SilentDeleted) => rejections.push(Rejection::new(
			"DELETE",
			"/containers/proj-web-1",
			"",
			Reply::Silent,
			true,
		)),
		Some(Removal::SilentKept) => rejections.push(Rejection::new(
			"DELETE",
			"/containers/proj-web-1",
			"",
			Reply::Silent,
			false,
		)),
	}
	match create {
		None | Some(Create::Id) => {}
		Some(Create::Refused) => rejections.push(Rejection::new(
			"POST",
			"/containers/create",
			"proj-web-1",
			Reply::Status(500, r#"{"message":"create refused"}"#),
			false,
		)),
		Some(Create::NoId) => rejections.push(Rejection::new(
			"POST",
			"/containers/create",
			"proj-web-1",
			Reply::Status(201, r#"{"Warnings":[]}"#),
			true,
		)),
		Some(Create::SilentCreated) => rejections.push(Rejection::new(
			"POST",
			"/containers/create",
			"proj-web-1",
			Reply::Silent,
			true,
		)),
		Some(Create::SilentNotCreated) => rejections.push(Rejection::new(
			"POST",
			"/containers/create",
			"proj-web-1",
			Reply::Silent,
			false,
		)),
	}
	let local = Local::with_rejections(
		vec![],
		&serde_json::Value::Array(listed).to_string(),
		rejections,
	);
	let file = crate::parse_str(FPM_WEB).expect("parse");
	let result = Engine::with_base_dir(local.client(), "proj".into(), base.to_path_buf())
		.up(&file)
		.await;
	(local, result)
}

/// The oracle. It reads the daemon's own final listing and nothing the engine
/// decided: the replica is restarted once exactly when a running container still
/// carries the id the old container had.
fn oracle(local: &Local, old_id: &str) -> usize {
	let survives = local
		.listing()
		.as_array()
		.expect("the listing is an array")
		.iter()
		.any(|entry| {
			entry["Id"] == old_id
				&& entry["State"] == "running"
				&& entry["Names"]
					.as_array()
					.is_some_and(|names| names.iter().any(|n| n == "/proj-web-1"))
		});
	usize::from(survives)
}

/// Every row of the table: one replica of `web` whose cause `fpm` is replaced.
#[tokio::test]
async fn every_combination_for_a_replaced_cause_matches_the_oracle() {
	let table = rows();
	let mut disagreements = Vec::new();
	for (old, removal, create) in table.iter().copied() {
		let base = tempfile::tempdir().expect("tempdir");
		let (local, _result) = run_row(base.path(), old, removal, create).await;
		let expected = oracle(&local, "id-proj-web-1");
		let restarts = local.count("/containers/proj-web-1/restart");
		if restarts != expected {
			disagreements.push(format!(
				"{old:?} {removal:?} {create:?}: restarted {restarts}, oracle {expected}"
			));
		}
		// The order: a removal that failed leaves the name with the old container, so no
		// rename follows it, and a create that failed removes and renames nothing.
		let requests = local.requests();
		let removed = requests
			.iter()
			.any(|r| r.starts_with("DELETE ") && r.contains("/containers/proj-web-1?"));
		let renamed = requests
			.iter()
			.any(|r| r.contains("/proj-web-1-podup-new/rename"));
		let removal_failed = matches!(
			removal,
			Some(Removal::Refused | Removal::SilentKept | Removal::SilentDeleted)
		);
		let create_failed = matches!(create, Some(Create::Refused | Create::SilentNotCreated));
		if (removal_failed && renamed) || (create_failed && (removed || renamed)) {
			disagreements.push(format!(
				"{old:?} {removal:?} {create:?}: out of order: {requests:?}"
			));
		}
	}
	assert!(
		disagreements.is_empty(),
		"{} of {} rows disagree with the oracle:\n{}",
		disagreements.len(),
		table.len(),
		disagreements.join("\n")
	);
	assert_eq!(table.len(), 22, "the number of rows the daemon can produce");
}

/// `c` is replaced, and so is `b-1`, which is recreated under a new id. `b-2` is kept
/// and live on the old `c`; `a-1` depends on `b`, which is a cause. Each old replica
/// restarts once; the recreated `b-1` and `c-1` are new containers and do not.
const CHAIN_C_B_A_SCALED: &str = "services:\n  c:\n    image: alpine:latest\n    pull_policy: never\n  b:\n    image: alpine:latest\n    pull_policy: never\n    scale: 2\n    depends_on:\n      c:\n        condition: service_started\n        restart: true\n  a:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      b:\n        condition: service_started\n        restart: true\n";

#[tokio::test]
async fn a_chain_of_replaced_causes_restarts_each_old_replica_once() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(CHAIN_C_B_A_SCALED).expect("parse");
	let hashes = first_hashes(CHAIN_C_B_A_SCALED, base.path()).await;
	let listing = serde_json::Value::Array(vec![
		entry("proj-c-1", "c", STALE, "running", false),
		entry("proj-b-1", "b", STALE, "running", false),
		entry("proj-b-2", "b", &hashes["proj-b-2"], "running", false),
		entry("proj-a-1", "a", &hashes["proj-a-1"], "running", false),
	])
	.to_string();
	let local = Local::with(vec![], &listing, None, None);
	Engine::with_base_dir(local.client(), "proj".into(), base.path().to_path_buf())
		.up(&file)
		.await
		.expect("the run succeeds");
	assert_eq!(
		local.count("/containers/proj-a-1/restart"),
		1,
		"a-1 is live on the replaced b"
	);
	assert_eq!(
		local.count("/containers/proj-b-2/restart"),
		1,
		"b-2 is live on the replaced c"
	);
	assert_eq!(
		local.count("/containers/proj-b-1/restart"),
		0,
		"b-1 is a new container"
	);
	assert_eq!(
		local.count("/containers/proj-c-1/restart"),
		0,
		"c-1 is a new container"
	);
}

/// `fpm` is replaced and its required `post_start` hook exits 3: `up` fails with the
/// hook's error, and `web-1`, still live on the removed `fpm-1`, is restarted once.
const FPM_HOOK_WEB: &str = "services:\n  fpm:\n    image: alpine:latest\n    pull_policy: never\n    post_start:\n      - command: check\n  web:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      fpm:\n        condition: service_started\n        restart: true\n";

#[tokio::test]
async fn a_required_hook_failure_still_restarts_the_dependents_of_the_replacement() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(FPM_HOOK_WEB).expect("parse");
	let hashes = first_hashes(FPM_HOOK_WEB, base.path()).await;
	let listing = serde_json::Value::Array(vec![
		entry("proj-fpm-1", "fpm", STALE, "running", false),
		entry("proj-web-1", "web", &hashes["proj-web-1"], "running", false),
	])
	.to_string();
	let local = Local::with_rejections(
		vec![],
		&listing,
		vec![Rejection::new(
			"GET",
			"/exec/",
			"",
			Reply::Status(200, r#"{"ExitCode":3}"#),
			false,
		)],
	);
	let err = Engine::with_base_dir(local.client(), "proj".into(), base.path().to_path_buf())
		.up(&file)
		.await
		.expect_err("the hook exits 3");
	assert!(err.to_string().contains("status 3"), "{err}");
	assert_eq!(
		local.count("/containers/proj-web-1/restart"),
		1,
		"web-1 still points at the removed fpm-1"
	);
}
