//! What a failed `up` leaves behind, and what the operator is told about it.
//!
//! The report is best effort on purpose: the failure that brought it here is
//! already decided, so the listing that feeds it must never replace that
//! error, and must never hold the terminal for a full client deadline.

#[cfg(unix)]
use crate::engine::fake_podman::{self, FakePodman, FakeReply};
#[cfg(unix)]
use crate::engine::Engine;

use crate::engine::lifecycle::up::left_created::left_created_note;

/// The project's containers as the daemon reports them: one that was created
/// and never started, one that the runtime calls `initialized`, one that
/// runs, one that is gone, and one that Podman calls `Configured` with a
/// capital letter.
#[cfg(unix)]
const LISTING: &str = r#"[
	{"Names":["/proj-web-1"],"State":"created"},
	{"Names":["/proj-cache-1"],"State":"initialized"},
	{"Names":["/proj-db-1"],"State":"running"},
	{"Names":["/proj-job-1"],"State":"exited"},
	{"Names":["/proj-worker-1"],"State":"Configured"}
]"#;

/// An engine bound to the fake daemon.
#[cfg(unix)]
fn engine(fake: &FakePodman) -> Engine {
	Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir())
}

/// A daemon whose container list is the fixture above.
#[cfg(unix)]
fn listing_host() -> FakePodman {
	fake_podman::start(|method, target| {
		if method == "GET" && target.contains("/containers/json") {
			(200, LISTING.to_string())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	})
}

/// The percent-decoded value of the `key=` parameter of a query string.
#[cfg(unix)]
fn query_param(query: &str, key: &str) -> Option<String> {
	for pair in query.split('&') {
		if let Some(value) = pair.strip_prefix(key) {
			return Some(percent_decode(value));
		}
	}
	None
}

/// A query value, percent-decoded.
#[cfg(unix)]
fn percent_decode(input: &str) -> String {
	let bytes = input.as_bytes();
	let mut out = Vec::with_capacity(bytes.len());
	let mut i = 0;
	while i < bytes.len() {
		match bytes[i] {
			b'%' if i + 2 < bytes.len() => {
				let hex =
					std::str::from_utf8(&bytes[i + 1..i + 3]).expect("the escape is ASCII hex");
				out.push(u8::from_str_radix(hex, 16).expect("the escape holds a byte"));
				i += 3;
			}
			other => {
				out.push(other);
				i += 1;
			}
		}
	}
	String::from_utf8(out).expect("the decoded query is UTF-8")
}

/// Nothing was left behind, so there is nothing to say about it.
#[test]
fn no_container_left_created_is_no_note() {
	assert_eq!(left_created_note(&[]), None);
}

/// The note names every container of the project that is created and not
/// started, and it says what the list is and what to do about it.
#[test]
fn the_note_names_the_containers_that_were_left_behind() {
	let names = vec!["proj-web-1".to_string(), "proj-worker-2".to_string()];
	assert_eq!(
		left_created_note(&names),
		Some(
			"up did not finish. Containers of this project that are created but not started: \
			 proj-web-1, proj-worker-2. Check them with `podman ps -a` before running the \
			 command again"
				.to_string()
		)
	);
	assert_eq!(
		left_created_note(&["proj-web-1".to_string()]),
		Some(
			"up did not finish. Containers of this project that are created but not started: \
			 proj-web-1. Check them with `podman ps -a` before running the command again"
				.to_string()
		)
	);
}

/// Only the containers that were never started are named. A running one and
/// an exited one are not left behind, and the state is read the way Podman
/// writes it, whatever the case.
#[cfg(unix)]
#[tokio::test]
async fn only_the_containers_that_never_started_are_named() {
	let fake = listing_host();

	let names = engine(&fake).created_not_started().await;

	assert_eq!(
		names,
		vec![
			"proj-cache-1".to_string(),
			"proj-web-1".to_string(),
			"proj-worker-1".to_string()
		]
	);
}

/// A container the daemon lists twice under one name is named once.
#[cfg(unix)]
#[tokio::test]
async fn a_name_listed_twice_is_named_once() {
	let fake = fake_podman::start(|method, target| {
		if method == "GET" && target.contains("/containers/json") {
			(
				200,
				r#"[
	{"Names":["/proj-web-1"],"State":"created"},
	{"Names":["/proj-web-1"],"State":"created"}
]"#
				.to_string(),
			)
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});

	let names = engine(&fake).created_not_started().await;

	assert_eq!(names, vec!["proj-web-1".to_string()]);
}

/// The listing asks the daemon for the containers of this project only: the
/// request carries the project's own label and no other.
#[cfg(unix)]
#[tokio::test]
async fn the_listing_asks_for_this_project_only() {
	let fake = listing_host();

	engine(&fake).created_not_started().await;

	let requests = fake.requests.lock().unwrap().clone();
	let request = requests
		.iter()
		.find(|r| r.starts_with("GET ") && r.contains("/containers/json"))
		.expect("the listing was requested");
	let query = request
		.split_once('?')
		.expect("the listing carries a query string")
		.1;
	let filters = query_param(query, "filters=").expect("the listing carries a filter");
	assert!(
		filters.contains("podup.project=proj"),
		"the listing must be scoped to the project, got {filters}"
	);
	assert_eq!(
		filters.matches("podup.project=").count(),
		1,
		"the listing must be scoped to this project only, got {filters}"
	);
}

/// A daemon that cannot answer the listing leaves nothing to name, and the
/// failure that brought us here is untouched.
#[cfg(unix)]
#[tokio::test]
async fn a_listing_that_fails_leaves_nothing_to_name() {
	let fake = fake_podman::start(|method, target| {
		if method == "GET" && target.contains("/containers/json") {
			(500, r#"{"message":"storage is on fire"}"#.to_string())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});

	let names = engine(&fake).created_not_started().await;

	assert!(
		names.is_empty(),
		"a listing that failed must not name anything: {names:?}"
	);
}

/// A daemon that takes the request and never answers it must not pin the
/// terminal: the budget ends the wait, not the client's own deadline.
#[cfg(unix)]
#[tokio::test]
async fn a_listing_that_is_never_answered_gives_up_on_its_own() {
	let fake = fake_podman::start_replying(|method, target| {
		if method == "GET" && target.contains("/containers/json") {
			// The clock is frozen when the request arrives, so the client's
			// own deadline is the only other timer and the frozen clock
			// reaches it without the test waiting for it.
			tokio::time::pause();
			return FakeReply::Silent;
		}
		FakeReply::Body(200, String::new())
	});

	let start = tokio::time::Instant::now();
	let names = engine(&fake).created_not_started().await;
	let elapsed = start.elapsed();

	assert!(
		names.is_empty(),
		"a listing that was never answered must not name anything: {names:?}"
	);
	assert!(
		elapsed < std::time::Duration::from_secs(60),
		"the wait must end on the listing budget, not on the client deadline: {elapsed:?}"
	);
}

/// A container the daemon lists without a name is skipped: there is nobody to
/// name to the operator.
#[cfg(unix)]
#[tokio::test]
async fn a_container_without_a_name_is_skipped() {
	let fake = fake_podman::start(|method, target| {
		if method == "GET" && target.contains("/containers/json") {
			(200, r#"[{"Names":[],"State":"created"}]"#.to_string())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});

	let names = engine(&fake).created_not_started().await;

	assert!(
		names.is_empty(),
		"a container without a name must be skipped: {names:?}"
	);
}

/// A failed `up` reports the failure that stopped it. The listing that names
/// what was left behind is best effort, so it must not turn the create error
/// into something else.
#[cfg(unix)]
#[tokio::test]
async fn a_failed_up_still_reports_the_create_error() {
	let fake = fake_podman::start(|method, target| {
		if method == "GET" && target.contains("/containers/json") {
			(
				200,
				r#"[{"Names":["/proj-web-1"],"State":"created"}]"#.to_string(),
			)
		} else if method == "POST" && target.contains("/containers/create") {
			(500, r#"{"message":"storage is on fire"}"#.to_string())
		} else if method == "GET" && target.contains("/images/") {
			(200, r#"{"Id":"aaaa"}"#.to_string())
		} else if method == "POST" && target.contains("/images/pull") {
			(200, String::new())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let file = crate::parse_str("services:\n  web:\n    image: img\n    pull_policy: never\n")
		.expect("the fixture parses");

	let err = engine(&fake)
		.up_with_options(&file, false, &[], &[], false, false, false, false)
		.await
		.expect_err("a create that fails must fail the up");

	assert!(
		matches!(&err, crate::error::ComposeError::Podman(e) if e.is_status(500)),
		"the create error is the one to report, got {err:?}"
	);
	// The report asked the daemon what was left behind, after the run had
	// already failed: the listing before the work and the one after it.
	let listings = fake
		.requests
		.lock()
		.unwrap()
		.iter()
		.filter(|r| r.starts_with("GET ") && r.contains("/containers/json"))
		.count();
	assert_eq!(
		listings, 2,
		"the report must read the listing once, on top of the one the run reads"
	);
}

/// A run that was asked not to start anything leaves every container in
/// `created` on purpose, so there is nothing to report: the listing the
/// report would read is never asked for.
#[cfg(unix)]
#[tokio::test]
async fn a_create_that_was_not_asked_to_start_reports_nothing() {
	let fake = fake_podman::start(|method, target| {
		if method == "GET" && target.contains("/containers/json") {
			(
				200,
				r#"[{"Names":["/proj-web-1"],"State":"created"}]"#.to_string(),
			)
		} else if method == "POST" && target.contains("/containers/create") {
			(500, r#"{"message":"storage is on fire"}"#.to_string())
		} else if method == "GET" && target.contains("/images/") {
			(200, r#"{"Id":"aaaa"}"#.to_string())
		} else if method == "POST" && target.contains("/images/pull") {
			(200, String::new())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let file = crate::parse_str("services:\n  web:\n    image: img\n    pull_policy: never\n")
		.expect("the fixture parses");

	let err = engine(&fake)
		.create_with_options(&file, &[], &[], false, false, false)
		.await
		.expect_err("a create that fails must fail the run");

	assert!(
		matches!(&err, crate::error::ComposeError::Podman(e) if e.is_status(500)),
		"the create error is the one to report, got {err:?}"
	);
	// The run reads the listing once by itself. A run that was not asked to
	// start anything must not read it a second time for the report: every
	// container is in `created` on purpose here.
	let listings = fake
		.requests
		.lock()
		.unwrap()
		.iter()
		.filter(|r| r.starts_with("GET ") && r.contains("/containers/json"))
		.count();
	assert_eq!(
		listings, 1,
		"a run that was not asked to start anything must not read the listing for the report"
	);
}
