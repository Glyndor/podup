//! An optional service that did not complete is tolerated, and what it did before
//! it stopped still counts: a replaced container is a cause for its dependents,
//! whatever the start or the create answered.

use super::super::post_start_daemon::{until_signalled, Hook, Local};
use super::super::restart_fixtures::*;
use crate::engine::Engine;

use std::future::Future;
use std::pin::{pin, Pin};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::Notify;

/// `api` restarts with `db`, and declares `db` optional.
const OPTIONAL_DB: &str = "services:\n  db:\n    image: alpine:latest\n    pull_policy: never\n  api:\n    image: alpine:latest\n    pull_policy: never\n    pre_stop:\n      - command: stop\n    depends_on:\n      db:\n        condition: service_started\n        restart: true\n        required: false\n";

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

/// The hashes of a first `up` of `OPTIONAL_DB` over an empty daemon.
async fn first_hashes(base: &std::path::Path) -> std::collections::HashMap<String, String> {
	let file = crate::parse_str(OPTIONAL_DB).expect("parse");
	let first = Local::with(vec![], "[]", None, None);
	Engine::with_base_dir(first.client(), "proj".into(), base.to_path_buf())
		.up(&file)
		.await
		.expect("the first up succeeds");
	first.created_hashes()
}

/// `db-1` is stale and `api-1` runs at its hash; the daemon refuses the start of
/// `db-1` (`start_refused`) or the create of it (`create_refused`).
async fn optional_db_run(
	base: &std::path::Path,
	start_refused: bool,
	create_refused: bool,
) -> (Local, Result<(), crate::error::ComposeError>) {
	let file = crate::parse_str(OPTIONAL_DB).expect("parse");
	let hashes = first_hashes(base).await;
	let listing = serde_json::Value::Array(vec![
		entry("proj-db-1", "db", STALE, "running", false),
		entry("proj-api-1", "api", &hashes["proj-api-1"], "running", false),
	])
	.to_string();
	// The refusal is released at once: nothing waits on it, the answer is just a 500.
	let gate = Arc::new(Notify::new());
	gate.notify_one();
	let local = Local::with(
		vec![],
		&listing,
		create_refused.then_some("proj-db-1"),
		start_refused.then_some(("proj-db-1", gate)),
	);
	let engine = Engine::with_base_dir(local.client(), "proj".into(), base.to_path_buf());
	let result = engine.up(&file).await;
	(local, result)
}

#[tokio::test]
async fn optional_failed_start_after_removal_restarts_dependents() {
	let logs = Arc::new(Mutex::new(Vec::new()));
	let _guard = tracing::subscriber::set_default(crate::ui::log::capture(logs.clone()));
	tracing::callsite::rebuild_interest_cache();
	let _serial = super::super::LOG_CAPTURE.lock().await;
	let base = tempfile::tempdir().expect("tempdir");
	let (local, result) = optional_db_run(base.path(), true, false).await;
	result.expect("an optional db whose start is refused is a warning");
	let text = String::from_utf8(logs.lock().unwrap().clone()).unwrap();
	assert!(text.contains("optional service db did not start"), "{text}");
	assert_eq!(
		local.count("/containers/proj-api-1/restart"),
		1,
		"db's old container was removed in this run: api restarts once"
	);
}

#[tokio::test]
async fn optional_refused_create_leaves_the_old_container_and_its_dependents_alone() {
	let logs = Arc::new(Mutex::new(Vec::new()));
	let _guard = tracing::subscriber::set_default(crate::ui::log::capture(logs.clone()));
	tracing::callsite::rebuild_interest_cache();
	let _serial = super::super::LOG_CAPTURE.lock().await;
	let base = tempfile::tempdir().expect("tempdir");
	let (local, result) = optional_db_run(base.path(), false, true).await;
	result.expect("an optional db whose create is refused is a warning");
	let text = String::from_utf8(logs.lock().unwrap().clone()).unwrap();
	assert!(text.contains("optional service db did not start"), "{text}");
	assert_eq!(
		local.count("/containers/proj-api-1/restart"),
		0,
		"db's create was refused before anything was removed, so api is not restarted"
	);
}

/// A service whose `post_start` hook never answers, with a one-second grace: the
/// deadline is the grace plus the thirty-second margin, not the grace alone.
#[tokio::test(start_paused = true)]
async fn post_start_with_one_second_grace_has_a_thirty_second_margin() {
	let file = crate::parse_str(
		"services:\n  web:\n    image: x\n    stop_grace_period: 1s\n    post_start:\n      - command: check\n",
	)
	.expect("parse");
	let local = Local::start(vec![Hook::Hang]);
	let engine = Engine::with_base_dir(local.client(), "proj".into(), std::env::temp_dir());
	let mut op = pin!(engine.run_post_start_hooks("proj-web-1", &file.services["web"]));
	until_signalled(&local.started(1), &mut op).await;
	tokio::time::advance(Duration::from_secs(30)).await;
	let still_running =
		std::future::poll_fn(|cx| std::task::Poll::Ready(op.as_mut().poll(cx).is_pending())).await;
	assert!(still_running, "the hook has until 31 seconds");
	tokio::time::advance(Duration::from_secs(1)).await;
	let err = settle(&mut op)
		.await
		.expect_err("the hook times out at 31 seconds");
	assert!(
		err.to_string().contains("did not finish within 31.0s"),
		"{err}"
	);
}
