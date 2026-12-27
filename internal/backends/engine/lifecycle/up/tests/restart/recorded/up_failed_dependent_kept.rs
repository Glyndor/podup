//! A service that fails in this run still has its own live replicas to restart,
//! and so does a blocked dependent: a replica still bound to a container this run
//! removed or replaced is restarted. Blocking holds back only starts and creates.

use super::super::post_start_daemon::Local;
use super::super::restart_fixtures::*;
use super::super::restart_fixtures::{Rejection, Reply};
use crate::engine::Engine;

/// `web` scales to two and requires `db`, which is replaced.
const WEB_REQUIRED: &str = "services:\n  db:\n    image: alpine:latest\n    pull_policy: never\n  web:\n    image: alpine:latest\n    pull_policy: never\n    scale: 2\n    depends_on:\n      db:\n        condition: service_started\n        restart: true\n";

/// The same, with `api` declaring `web` optional, so `web`'s failure is tolerated.
const WEB_TOLERATED: &str = "services:\n  db:\n    image: alpine:latest\n    pull_policy: never\n  web:\n    image: alpine:latest\n    pull_policy: never\n    scale: 2\n    depends_on:\n      db:\n        condition: service_started\n        restart: true\n  api:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      web:\n        condition: service_started\n        required: false\n";

/// The hashes of a first `up` of `yaml` over an empty daemon.
pub(super) async fn first_hashes(
	yaml: &str,
	base: &std::path::Path,
) -> std::collections::HashMap<String, String> {
	let file = crate::parse_str(yaml).expect("parse");
	let first = Local::with(vec![], "[]", None, None);
	Engine::with_base_dir(first.client(), "proj".into(), base.to_path_buf())
		.up(&file)
		.await
		.expect("the first up succeeds");
	first.created_hashes()
}

/// `db-1` is stale; `web-1` runs at its hash and `web-2` is stale. The create of
/// `web-2` is refused, after its old container was removed.
async fn web_run(yaml: &str) -> (Local, Result<(), crate::error::ComposeError>) {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(yaml).expect("parse");
	let hashes = first_hashes(yaml, base.path()).await;
	let listing = serde_json::Value::Array(vec![
		entry("proj-db-1", "db", STALE, "running", false),
		entry("proj-web-1", "web", &hashes["proj-web-1"], "running", false),
		entry("proj-web-2", "web", STALE, "running", false),
	])
	.to_string();
	let local = Local::with(vec![], &listing, Some("proj-web-2"), None);
	let engine = Engine::with_base_dir(local.client(), "proj".into(), base.path().to_path_buf());
	let result = engine.up(&file).await;
	(local, result)
}

/// `web` fails and is required by nothing: its kept replica is restarted once, its
/// replica that was never created is not, and `up` still fails with the create error.
#[tokio::test]
async fn failed_service_restarts_its_kept_replica() {
	let (local, result) = web_run(WEB_REQUIRED).await;
	let error = result.expect_err("a refused create of a required service fails up");
	assert!(error.to_string().contains("create refused"), "{error}");
	assert_eq!(
		local.count("/containers/proj-web-1/restart"),
		1,
		"web-1 still points at the removed db container"
	);
	assert_eq!(
		local.count("/containers/proj-web-2/restart"),
		1,
		"web-2's create was refused, so its old container is still there and is restarted"
	);
}

/// The mirror: `web` is optional for `api`, so its failure is a warning and it is
/// not in the failed list. Its kept replica is restarted once all the same.
#[tokio::test]
async fn tolerated_service_restarts_its_kept_replica() {
	let (local, result) = web_run(WEB_TOLERATED).await;
	result.expect("an optional web whose create is refused is a warning");
	assert_eq!(local.count("/containers/proj-web-1/restart"), 1);
	assert_eq!(
		local.count("/containers/proj-web-2/restart"),
		1,
		"web-2's old container is still there after its refused create"
	);
}

/// `a` scales to two; `b` requires `a` and `c` requires `b`, all with restart edges.
const CHAIN: &str = "services:\n  a:\n    image: alpine:latest\n    pull_policy: never\n    scale: 2\n  b:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      a:\n        condition: service_started\n        restart: true\n  c:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      b:\n        condition: service_started\n        restart: true\n";

/// `a-1` is replaced and the create of `a-2` is refused, so `a` fails. `b-1` is live
/// on the old `a-1` and is restarted once. `c-1` is live on `b-1`, which this run
/// restarted but did not replace: the cascade restarts only the dependents of a
/// replaced service, so `c-1` is left as it is.
#[tokio::test]
async fn failed_cause_restarts_one_level_of_a_dependent_chain() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(CHAIN).expect("parse");
	let hashes = first_hashes(CHAIN, base.path()).await;
	let listing = serde_json::Value::Array(vec![
		entry("proj-a-1", "a", STALE, "running", false),
		entry("proj-b-1", "b", &hashes["proj-b-1"], "running", false),
		entry("proj-c-1", "c", &hashes["proj-c-1"], "running", false),
	])
	.to_string();
	let local = Local::with(vec![], &listing, Some("proj-a-2"), None);
	let err = Engine::with_base_dir(local.client(), "proj".into(), base.path().to_path_buf())
		.up(&file)
		.await
		.expect_err("a-2's refused create fails up");
	assert!(err.to_string().contains("create refused"), "{err}");
	assert_eq!(
		local.count("/containers/proj-b-1/restart"),
		1,
		"b-1 points at the replaced a-1"
	);
	assert_eq!(
		local.count("/containers/proj-c-1/restart"),
		0,
		"c-1 depends on a restarted service only"
	);
}

/// A dependent whose profile is not enabled is not part of the project this run
/// selects, so `up` leaves it alone even though its cause was replaced.
#[tokio::test]
async fn a_dependent_whose_profile_is_off_is_left_alone() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(PROFILED).expect("parse");
	let first = Local::with(vec![], "[]", None, None);
	Engine::with_base_dir(first.client(), "proj".into(), base.path().to_path_buf())
		.up_with_options(
			&file,
			false,
			&["extra".to_string()],
			&[],
			false,
			false,
			false,
			false,
		)
		.await
		.expect("the first up succeeds");
	let hashes = first.created_hashes();
	drop(first);
	let listing = serde_json::Value::Array(vec![
		entry("proj-db-1", "db", STALE, "running", false),
		entry("proj-web-1", "web", &hashes["proj-web-1"], "running", false),
	])
	.to_string();
	let local = Local::with(vec![], &listing, None, None);
	Engine::with_base_dir(local.client(), "proj".into(), base.path().to_path_buf())
		.up(&file)
		.await
		.expect("the run succeeds");
	assert_eq!(
		local.count("/containers/proj-web-1/restart"),
		0,
		"web is outside the selection"
	);
}

/// `web` has the profile `extra`, which this run does not enable.
const PROFILED: &str = "services:\n  db:\n    image: alpine:latest\n    pull_policy: never\n  web:\n    image: alpine:latest\n    pull_policy: never\n    profiles: [\"extra\"]\n    depends_on:\n      db:\n        condition: service_started\n        restart: true\n";

/// An unprofiled dependent outside an explicit target list is still part of the
/// project, so `up web` restarts `api` when `web` is replaced: the `restart: true`
/// edge declares it, even though `api` was not named on the command line.
#[tokio::test]
async fn a_dependent_outside_the_target_list_is_restarted() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(WEB_API_TARGETS).expect("parse");
	let first = Local::with(vec![], "[]", None, None);
	Engine::with_base_dir(first.client(), "proj".into(), base.path().to_path_buf())
		.up(&file)
		.await
		.expect("the first up succeeds");
	let hashes = first.created_hashes();
	drop(first);
	let listing = serde_json::Value::Array(vec![
		entry("proj-web-1", "web", STALE, "running", false),
		entry("proj-api-1", "api", &hashes["proj-api-1"], "running", false),
	])
	.to_string();
	let local = Local::with(vec![], &listing, None, None);
	Engine::with_base_dir(local.client(), "proj".into(), base.path().to_path_buf())
		.up_with_options(
			&file,
			false,
			&[],
			&["web".to_string()],
			false,
			false,
			false,
			false,
		)
		.await
		.expect("the run succeeds");
	assert_eq!(
		local.count("/containers/proj-api-1/restart"),
		1,
		"api-1 points at the replaced web-1"
	);
}

/// `api` requires `web` with a restart edge and is not named on the command line.
const WEB_API_TARGETS: &str = "services:\n  web:\n    image: alpine:latest\n    pull_policy: never\n  api:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      web:\n        condition: service_started\n        restart: true\n";

/// `web` requires `fpm` with a restart edge; `fpm` is replaced in the same run.
pub(super) const FPM_WEB: &str = "services:\n  fpm:\n    image: alpine:latest\n    pull_policy: never\n  web:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      fpm:\n        condition: service_started\n        restart: true\n";

/// `web-1` is recreated by this run: its removal is issued and the daemon refuses
/// it (500), then the create of the same name is refused too (409), because the old
/// container still holds the name. The old `web-1` is still running on the removed
/// `fpm-1`, so it is restarted once: the name was never given to a container this
/// run created.
#[tokio::test]
async fn refused_delete_and_refused_create_restart_the_surviving_replica_once() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(FPM_WEB).expect("parse");
	let listing = serde_json::Value::Array(vec![
		entry("proj-fpm-1", "fpm", STALE, "running", false),
		entry("proj-web-1", "web", STALE, "running", false),
	])
	.to_string();
	let local = Local::with_rejections(
		vec![],
		&listing,
		vec![
			Rejection::new(
				"DELETE",
				"/containers/proj-web-1",
				"",
				Reply::Status(500, r#"{"message":"delete refused"}"#),
				false,
			),
			Rejection::new(
				"POST",
				"/containers/create",
				"proj-web-1",
				Reply::Status(409, r#"{"message":"name in use"}"#),
				false,
			),
		],
	);
	let err = Engine::with_base_dir(local.client(), "proj".into(), base.path().to_path_buf())
		.up(&file)
		.await
		.expect_err("web-1's refused create fails up");
	assert!(err.to_string().contains("name in use"), "{err}");
	assert_eq!(
		local.count("/containers/proj-web-1/restart"),
		1,
		"the old web-1 still points at the removed fpm-1"
	);
}

/// `web` scales to two and requires `fpm`. `web-1` is current and kept; `web-2` has
/// no old container and its create is refused. Nothing is named `web-2` in the
/// listing, so the refused create must not put a restart of `web-2` in any plan.
#[tokio::test]
async fn refused_create_without_an_old_container_restarts_nothing_new() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(FPM_WEB_SCALED).expect("parse");
	let hashes = first_hashes(FPM_WEB_SCALED, base.path()).await;
	let listing = serde_json::Value::Array(vec![
		entry("proj-fpm-1", "fpm", STALE, "running", false),
		entry("proj-web-1", "web", &hashes["proj-web-1"], "running", false),
	])
	.to_string();
	let local = Local::with_rejections(
		vec![],
		&listing,
		vec![Rejection::new(
			"POST",
			"/containers/create",
			"proj-web-2",
			Reply::Status(409, r#"{"message":"conflict"}"#),
			false,
		)],
	);
	let err = Engine::with_base_dir(local.client(), "proj".into(), base.path().to_path_buf())
		.up(&file)
		.await
		.expect_err("web-2's refused create fails up");
	assert!(err.to_string().contains("conflict"), "{err}");
	assert_eq!(local.count("/containers/proj-web-1/restart"), 1);
	assert_eq!(local.count("/containers/proj-web-2/restart"), 0);
}

/// `web` scales to two and requires `fpm` with a restart edge.
const FPM_WEB_SCALED: &str = "services:\n  fpm:\n    image: alpine:latest\n    pull_policy: never\n  web:\n    image: alpine:latest\n    pull_policy: never\n    scale: 2\n    depends_on:\n      fpm:\n        condition: service_started\n        restart: true\n";

/// `d` runs from its own image, so a rejection on that image's inspect reaches
/// only the kept path of `d`. `d` requires `db` with a restart edge; `e` requires
/// `d` optionally (`OPTIONAL_E`) or required (`REQUIRED_E`).
const KEPT_D: &str = "services:\n  db:\n    image: alpine:latest\n    pull_policy: never\n  d:\n    image: busybox:latest\n    pull_policy: never\n    depends_on:\n      db:\n        condition: service_started\n        restart: true\n";
const OPTIONAL_E: &str = "  e:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      d:\n        condition: service_started\n        required: false\n";
const REQUIRED_E: &str = "  e:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      d:\n        condition: service_started\n";

/// `d-1` is current and kept, and `db` is replaced. The inspect of `d-1`'s image
/// answers 500 on the kept path, after the replica was decided to be kept.
async fn kept_d_with_refused_inspect(
	yaml: &str,
) -> (Local, Result<(), crate::error::ComposeError>) {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(yaml).expect("parse");
	let hashes = first_hashes(yaml, base.path()).await;
	let listing = serde_json::Value::Array(vec![
		entry("proj-db-1", "db", STALE, "running", false),
		entry("proj-d-1", "d", &hashes["proj-d-1"], "running", false),
		entry("proj-e-1", "e", &hashes["proj-e-1"], "running", false),
	])
	.to_string();
	let local = Local::with_rejections(
		vec![],
		&listing,
		vec![Rejection::new(
			"GET",
			"/busybox",
			"",
			Reply::Status(500, r#"{"message":"image gone"}"#),
			false,
		)],
	);
	let result = Engine::with_base_dir(local.client(), "proj".into(), base.path().to_path_buf())
		.up(&file)
		.await;
	(local, result)
}

/// `e` requires `d` optionally, so a failure of `d` is a warning. The kept `d-1`
/// still points at the replaced `db` container, so it is restarted once.
#[tokio::test]
async fn optional_kept_replica_whose_inspect_fails_is_restarted() {
	let yaml = format!("{KEPT_D}{OPTIONAL_E}");
	let (local, result) = kept_d_with_refused_inspect(&yaml).await;
	result.expect("an optional d whose inspect fails is a warning");
	assert_eq!(
		local.count("/containers/proj-d-1/restart"),
		1,
		"d-1 is live on the replaced db container"
	);
}

/// The mirror with `e` requiring `d`: `up` fails with the inspect's error, and the
/// kept `d-1` is still restarted once.
#[tokio::test]
async fn required_kept_replica_whose_inspect_fails_is_restarted() {
	let yaml = format!("{KEPT_D}{REQUIRED_E}");
	let (local, result) = kept_d_with_refused_inspect(&yaml).await;
	let error = result.expect_err("a required d whose inspect fails fails up");
	assert!(error.to_string().contains("image gone"), "{error}");
	assert_eq!(local.count("/containers/proj-d-1/restart"), 1);
}

/// A replica recorded as kept before its inspect, whose hash then differs, is
/// replaced: its removal is accepted and its create answers with a new id. Its old
/// container is gone and the new one is not restarted as a kept candidate.
#[tokio::test]
async fn a_kept_replica_later_replaced_is_not_also_kept() {
	let base = tempfile::tempdir().expect("tempdir");
	let yaml = format!("{KEPT_D}{REQUIRED_E}");
	let file = crate::parse_str(&yaml).expect("parse");
	let listing = serde_json::Value::Array(vec![
		entry("proj-db-1", "db", STALE, "running", false),
		entry("proj-d-1", "d", STALE, "running", false),
		entry("proj-e-1", "e", STALE, "running", false),
	])
	.to_string();
	let local = Local::with(vec![], &listing, None, None);
	Engine::with_base_dir(local.client(), "proj".into(), base.path().to_path_buf())
		.up(&file)
		.await
		.expect("the run succeeds");
	assert_eq!(
		local.count("/containers/proj-d-1/restart"),
		0,
		"d-1 was replaced in this run: its new container is not a candidate"
	);
}

/// `web` is stale and its removal is refused, and its create gets no answer and
/// creates nothing: the old container survives under the name, so it is restarted
/// once.
#[tokio::test]
async fn refused_delete_and_unanswered_create_restart_the_surviving_replica_once() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(FPM_WEB).expect("parse");
	let listing = serde_json::Value::Array(vec![
		entry("proj-fpm-1", "fpm", STALE, "running", false),
		entry("proj-web-1", "web", STALE, "running", false),
	])
	.to_string();
	let local = Local::with_rejections(
		vec![],
		&listing,
		vec![
			Rejection::new(
				"DELETE",
				"/containers/proj-web-1",
				"",
				Reply::Status(500, r#"{"message":"delete refused"}"#),
				false,
			),
			Rejection::new(
				"POST",
				"/containers/create",
				"proj-web-1",
				Reply::Silent,
				false,
			),
		],
	);
	let _ = Engine::with_base_dir(local.client(), "proj".into(), base.path().to_path_buf())
		.up(&file)
		.await;
	assert_eq!(
		local.count("/containers/proj-web-1/restart"),
		1,
		"the old web-1 survives"
	);
}

/// `web` is stale and its removal is accepted; the create answers 201 without a
/// container id. The container exists under the name and it is the new one, so it
/// is not restarted.
#[tokio::test]
async fn created_without_id_after_accepted_delete_is_not_restarted() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(FPM_WEB).expect("parse");
	let listing = serde_json::Value::Array(vec![
		entry("proj-fpm-1", "fpm", STALE, "running", false),
		entry("proj-web-1", "web", STALE, "running", false),
	])
	.to_string();
	let local = Local::with_rejections(
		vec![],
		&listing,
		vec![Rejection::new(
			"POST",
			"/containers/create",
			"proj-web-1",
			Reply::Status(201, r#"{"Warnings":[]}"#),
			true,
		)],
	);
	let _ = Engine::with_base_dir(local.client(), "proj".into(), base.path().to_path_buf())
		.up(&file)
		.await;
	assert_eq!(
		local.count("/containers/proj-web-1/restart"),
		0,
		"web-1 is the new container"
	);
}

/// `web` and `third` both need `fpm`; `third` is independent of `web` and its start is
/// refused, so the run fails after `fpm` was replaced.
pub(super) const FPM_WEB_THIRD: &str = "services:\n  fpm:\n    image: alpine:latest\n    pull_policy: never\n  web:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      fpm:\n        condition: service_started\n        restart: true\n  third:\n    image: alpine:latest\n    pull_policy: never\n    depends_on:\n      fpm:\n        condition: service_started\n";

/// `web-1` is stale and survives: its removal is refused and its create is refused.
/// The run fails on `third`'s refused start (or on `web`'s refused create, whichever
/// comes first), and `web-1`, still live on the removed `fpm-1`, is restarted once.
#[tokio::test]
async fn a_failing_run_restarts_a_surviving_dependent_once() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(FPM_WEB_THIRD).expect("parse");
	let listing = serde_json::Value::Array(vec![
		entry("proj-fpm-1", "fpm", STALE, "running", false),
		entry("proj-web-1", "web", STALE, "running", false),
	])
	.to_string();
	let local = Local::with_rejections(
		vec![],
		&listing,
		vec![
			Rejection::new(
				"DELETE",
				"/containers/proj-web-1",
				"",
				Reply::Status(500, r#"{"message":"delete refused"}"#),
				false,
			),
			Rejection::new(
				"POST",
				"/containers/create",
				"proj-web-1",
				Reply::Status(409, r#"{"message":"create refused"}"#),
				false,
			),
			Rejection::new(
				"POST",
				"/containers/proj-third-1/start",
				"",
				Reply::Status(500, r#"{"message":"start refused"}"#),
				false,
			),
		],
	);
	let err = Engine::with_base_dir(local.client(), "proj".into(), base.path().to_path_buf())
		.up(&file)
		.await
		.expect_err("the run fails");
	let text = err.to_string();
	assert!(
		text.contains("start refused") || text.contains("create refused"),
		"{text}"
	);
	assert_eq!(
		local.count("/containers/proj-web-1/restart"),
		1,
		"web-1 still points at the removed fpm-1"
	);
}
