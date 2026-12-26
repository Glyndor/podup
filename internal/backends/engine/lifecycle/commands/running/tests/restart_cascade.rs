//! `restart` cascades to dependents that declare `restart: true`: the rows it
//! draws, the order of its requests, and which error it returns when several
//! containers refuse.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::AtomicBool;

use crate::engine::fake_podman::{self, FakePodman};
use crate::engine::Engine;
use crate::error::ComposeError;
use crate::ui::progress::capture::Capture;

const COMPOSE: &str = "services:\n  db:\n    image: alpine:latest\n  web:\n    image: alpine:latest\n    depends_on:\n      db:\n        condition: service_started\n        restart: true\n";

/// One running replica each of `db` and `web`.
const LIVE: &str = r#"[{"Names":["/proj-db-1"],"State":"running","Labels":{"podup.service":"db","podup.config-hash":"h"}},{"Names":["/proj-web-1"],"State":"running","Labels":{"podup.service":"web","podup.config-hash":"h"}}]"#;

/// A daemon that lists the two replicas and refuses the restart of each
/// container named in `refusals` with its status code.
fn daemon(refusals: Vec<(&'static str, u16)>) -> FakePodman {
	fake_podman::start(move |method, target| {
		if method == "GET" && target.contains("/containers/json") {
			return (200, LIVE.to_string());
		}
		if method == "POST" && target.contains("/restart") {
			if let Some((_, code)) = refusals.iter().find(|(name, _)| target.contains(name)) {
				return (*code, format!(r#"{{"message":"refused {code}"}}"#));
			}
		}
		(200, "{}".to_string())
	})
}

fn restarts(fake: &FakePodman) -> Vec<String> {
	fake.requests
		.lock()
		.unwrap()
		.iter()
		.filter(|r| r.contains("/restart"))
		.cloned()
		.collect()
}

fn engine(fake: &FakePodman) -> Engine {
	Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir())
}

#[tokio::test]
async fn restart_of_db_closes_db_as_restarted_and_web_as_a_dependency() {
	let capture = Capture::start();
	let fake = daemon(vec![]);
	let file = crate::parse_str(COMPOSE).expect("parse");

	engine(&fake)
		.restart(&file, Some("db"))
		.await
		.expect("restart db must succeed");

	let verbs = capture.verbs();
	assert!(
		verbs
			.iter()
			.any(|(_, n, v)| n == "proj-db-1" && v == "Restarted"),
		"db closes as Restarted: {verbs:?}"
	);
	assert!(
		verbs
			.iter()
			.any(|(_, n, v)| n == "proj-web-1" && v == "Restarted (dependency)"),
		"web closes as a dependency restart: {verbs:?}"
	);
}

#[tokio::test]
async fn restart_returns_the_first_error_and_still_restarts_the_dependent() {
	let fake = daemon(vec![
		("/proj-db-1/restart", 500),
		("/proj-web-1/restart", 503),
	]);
	let file = crate::parse_str(COMPOSE).expect("parse");

	let result = engine(&fake).restart(&file, Some("db")).await;

	match result {
		Err(ComposeError::Podman(e)) => assert!(
			e.is_status(500),
			"the error returned is db's (500), not web's: {e:?}"
		),
		other => panic!("expected db's 500, got {other:?}"),
	}
	let sent = restarts(&fake);
	assert!(
		sent.iter().any(|r| r.contains("/proj-db-1/restart")),
		"db was asked to restart: {sent:?}"
	);
	assert!(
		sent.iter().any(|r| r.contains("/proj-web-1/restart")),
		"web's restart request was still sent after db failed: {sent:?}"
	);
}

/// The `up` cascade passes no direct targets: every row it draws is a dependency
/// restart, in level order.
#[tokio::test]
async fn restart_in_levels_without_targets_labels_every_row_as_a_dependency() {
	let capture = Capture::start();
	let fake = daemon(vec![]);
	let file = crate::parse_str(COMPOSE).expect("parse");
	let levels = vec![vec!["db".to_string()], vec!["web".to_string()]];
	let live = HashMap::from([
		("db".to_string(), vec!["proj-db-1".to_string()]),
		("web".to_string(), vec!["proj-web-1".to_string()]),
	]);
	let acted = AtomicBool::new(false);

	engine(&fake)
		.restart_in_levels(&file, &levels, &live, &HashSet::new(), &acted)
		.await
		.expect("restart must succeed");

	let verbs = capture.verbs();
	for container in ["proj-db-1", "proj-web-1"] {
		assert!(
			verbs
				.iter()
				.any(|(_, n, v)| n == container && v == "Restarted (dependency)"),
			"{container} closes as a dependency restart: {verbs:?}"
		);
	}
}
