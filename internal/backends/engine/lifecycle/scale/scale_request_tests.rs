//! Request-counting cases split out of `scale_tests.rs`, which reached the
//! 500-line hard limit. These are the ones that stand up a fake libpod
//! socket and assert how many round-trips a command makes (#1363, #1445,
//! #1742); the rest of the file is pure reconciliation logic with no
//! socket. The split follows that seam rather than a line count.

#[cfg(unix)]
use crate::engine::lifecycle::*;

// Every case in this file stands up a fake libpod socket, and the fixture
// binds a `UnixListener`, so the whole file is Unix-only. The imports and
// the helper carry the same `cfg` as the cases rather than the module
// carrying one, which is the shape `scale_tests.rs` already uses.
#[cfg(unix)]
use crate::engine::fake_podman;

#[cfg(unix)]
fn engine_with(client: crate::libpod::Client, project: &str) -> Engine {
	Engine::with_base_dir(client, project.into(), std::env::temp_dir())
}

/// #1445 is a round-trip count, so pin the count rather than only the values it
/// produces. Before it, every selected service cost its own `/containers/json`
/// GET; a project of N services made N of them. Nothing in the value assertions
/// above notices if that regresses (the names come back identical either way)
/// so a later refactor could quietly put the call back inside the loop.
///
/// Four services, and the fake records every request it answers. The assertion
/// is that exactly one container-list GET reaches the socket.
#[tokio::test]
#[cfg(unix)]
async fn logs_issues_one_container_list_for_the_whole_project() {
	let containers = r#"[
		{"Names":["/proj-web-1"],"State":"running","Labels":{"podup.service":"web","podup.config-hash":"h"}},
		{"Names":["/proj-api-1"],"State":"running","Labels":{"podup.service":"api","podup.config-hash":"h"}},
		{"Names":["/proj-db-1"],"State":"running","Labels":{"podup.service":"db","podup.config-hash":"h"}},
		{"Names":["/proj-cache-1"],"State":"running","Labels":{"podup.service":"cache","podup.config-hash":"h"}}
	]"#;
	let fake = fake_podman::start(move |method, target| {
		if method == "GET" && target.contains("/containers/json") {
			(200, containers.to_string())
		} else {
			// Every per-container logs stream 404s: this test is about how many
			// listing calls are made, not about what the streams carry.
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let e = engine_with(fake.client(), "proj");
	let file = crate::parse_str(
		"services:\n  web:\n    image: x\n  api:\n    image: x\n  db:\n    image: x\n  cache:\n    image: x\n",
	)
	.unwrap();

	// The per-container streams all 404, so the call itself is expected to
	// fail; the request log is what carries the answer.
	let _ = e.logs(&file, None, false).await;

	let lists = fake
		.requests
		.lock()
		.unwrap()
		.iter()
		.filter(|r| r.contains("/containers/json"))
		.count();
	assert_eq!(
		lists,
		1,
		"four services must share one container-list round-trip, not one each (#1445); \
		 requests were {:?}",
		fake.requests.lock().unwrap()
	);
}

/// A surplus replica's row opens with `Stopping` before the stop request,
/// moves to `Removing` before the delete, and closes with `Removed`. The row
/// used to appear only at `Removed`, with no start time and nothing on screen
/// during a ten-second grace (#1686).
#[tokio::test]
#[cfg(unix)]
async fn stop_and_remove_opens_the_row_before_the_stop_and_closes_it_removed() {
	let live_snap = r#"[{"Names":["/proj-web-1"]},{"Names":["/proj-web-2"]}]"#;
	// Pre-build the snapshot the production `run_up` hands the function
	// (no `/containers/json` here either; the fix takes the bulk snapshot
	// rather than refetching per-service, see `#1747`).
	let mut existing: std::collections::HashMap<
		String,
		crate::engine::lifecycle::ExistingContainer,
	> = std::collections::HashMap::new();
	for raw in ["proj-web-1", "proj-web-2"] {
		existing.insert(
			raw.to_string(),
			crate::engine::lifecycle::ExistingContainer {
				config_hash: None,
				image_id: String::new(),
				service: Some("web".to_string()),
				oneoff: false,
				pod_name: String::new(),
				working_dir: None,
			},
		);
	}
	let fake = fake_podman::start(move |method, target| {
		let _ = live_snap; // keep the literal in the closure for parity
		if (method == "POST" && target.contains("/stop"))
			|| (method == "DELETE" && target.contains("/proj-web-2?force=true"))
		{
			(200, String::new())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let e = engine_with(fake.client(), "proj");
	let capture = crate::ui::progress::capture::Capture::start();
	e.remove_surplus_replicas(
		"web",
		&crate::compose::types::Service::default(),
		1,
		&existing,
	)
	.await
	.expect("the surplus replica is removed");
	let verbs: Vec<String> = capture
		.verbs()
		.into_iter()
		.filter(|(_, name, _)| name == "proj-web-2")
		.map(|(_, _, verb)| verb)
		.collect();
	assert_eq!(
		verbs,
		vec!["Stopping", "Removing", "Removed"],
		"the row is opened before the stop and closed after the delete"
	);
}

/// #1747 (L4): the `up` walk with at least one `--scale` override used to
/// issue one project container-list GET at the top of `run_up` and then a
/// second GET per scale override inside `remove_surplus_replicas`, both for
/// the same `podup.project` filter shape (the second call added a
/// `podup.service=` predicate on top). With two overrides, that was three
/// `/containers/json` round trips against data that was already on hand
/// after the first GET. The fix pushes the bulk snapshot through
/// `remove_surplus_replicas`; the assertion here pins the round-trip count
/// to one for the bulk fetch alone, regardless of override count.
///
/// An `up` that fails lists the project once more at the very end, to name
/// the containers it left created and never started. That is why the log of
/// this test, whose `up` fails on purpose, ends with a second list request.
#[tokio::test]
#[cfg(unix)]
async fn up_with_a_scale_override_issues_one_project_list_get() {
	// Every `/containers/json` is a project list: the bulk snapshot the
	// scale work reconciles against, and the listing a failed `up` makes
	// at the end to name the containers it left created. Both carry the
	// same target shape, so they are told apart by where they sit in the
	// log, not by what they ask for. Every `/containers/<n>/stop` or
	// `/containers/<n>?force=true` is the per-replica reconcile work
	// `remove_surplus_replicas` does on top of the snapshot.
	let fake = fake_podman::start(|method, target| {
		if method == "GET" && target.contains("/containers/json") {
			(
				200,
				r#"[{"Names":["/proj-web-1"],"Labels":{"podup.service":"web","podup.config-hash":"h"}}]"#.to_string(),
			)
		} else if method == "POST" && target.contains("/stop")
			|| method == "DELETE" && target.contains("/proj-web-1?force=true")
		{
			(404, r#"{"message":"no such container"}"#.to_string())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let e = engine_with(fake.client(), "proj");
	let file = crate::parse_str("services:\n  web:\n    image: x\n").unwrap();
	let engine = e.with_scale_overrides(std::collections::HashMap::from([("web".to_string(), 2)]));
	// `up` will fail later (image-create paths 404, etc.); what carries the
	// assertion is the recorded request log.
	let _ = engine.up(&file).await;

	let log = fake.requests.lock().unwrap().clone();
	// Where the project lists sit in the log, in order.
	let lists: Vec<usize> = log
		.iter()
		.enumerate()
		.filter(|(_, r)| r.starts_with("GET ") && r.contains("/containers/json"))
		.map(|(i, _)| i)
		.collect();
	assert_eq!(
		lists.len(),
		2,
		"`up --scale` must issue one `/containers/json` fetch (the bulk snapshot), \
		 not one plus another per `--scale` override, and a failed `up` lists the \
		 project once more at the end; requests were {:?}",
		log
	);
	// Where the reconcile work sits: the stop of a surplus replica and its
	// forced removal.
	let reconcile: Vec<usize> = log
		.iter()
		.enumerate()
		.filter(|(_, r)| {
			(r.starts_with("POST ") && r.contains("/stop"))
				|| (r.starts_with("DELETE ") && r.contains("/containers/"))
		})
		.map(|(i, _)| i)
		.collect();
	// The note listing closes the walk, and the snapshot opens it: the
	// reconcile work runs between the two, with no list in the middle of
	// it.
	let note_is_last = lists[1] == log.len() - 1;
	let snapshot_opens = reconcile.iter().all(|&pos| pos > lists[0]);
	assert!(
		note_is_last && snapshot_opens,
		"the listing a failed `up` makes for its note must be the last request of the \
		 walk, and the bulk snapshot must come before every reconcile request; {} \
		 broke; requests were {:?}",
		if !note_is_last {
			"the note listing is not the last request"
		} else {
			"the snapshot does not come before every reconcile request"
		},
		log
	);
}
