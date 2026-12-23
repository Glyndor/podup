//! The per-service outcome of `up` and the errors of its replicas: what
//! `up_one_service` answers for a replaced, kept or created replica, a service
//! outside the profiles or the targets, and which replica's error is returned.

use super::restart_fixtures::*;
use crate::engine::fake_podman::{self, FakePodman};
use crate::engine::lifecycle::ExistingContainer;
use crate::engine::Engine;
use std::collections::HashMap;
use std::sync::Mutex;

/// The `up_one_service` outcome of `web` in a host whose listing is `existing`.
async fn outcome_of(
	fake: &FakePodman,
	base: &std::path::Path,
	yaml: &str,
	enabled: &[&str],
	target: Option<&[&str]>,
	existing: HashMap<String, ExistingContainer>,
	force: bool,
) -> crate::engine::lifecycle::up::restart_dependents::ServiceOutcome {
	let file = crate::parse_str(yaml).expect("parse");
	let enabled = enabled.iter().map(|s| s.to_string()).collect();
	let target = target.map(|t| t.iter().map(|s| s.to_string()).collect());
	Engine::with_base_dir(fake.client(), "proj".into(), base.to_path_buf())
		.up_one_service(
			"web",
			&file,
			&enabled,
			&target,
			&existing,
			false,
			force,
			true,
			&HashMap::new(),
		)
		.await
		.expect("up_one_service must succeed")
}

fn existing(name: &str, hash: &str) -> (String, ExistingContainer) {
	(
		name.to_string(),
		ExistingContainer {
			config_hash: Some(hash.to_string()),
			image_id: CURRENT.to_string(),
			service: Some("web".to_string()),
			oneoff: false,
		},
	)
}

const WEB_ONE: &str = "services:\n  web:\n    image: alpine:latest\n    pull_policy: never\n";
const WEB_THREE: &str =
	"services:\n  web:\n    image: alpine:latest\n    pull_policy: never\n    scale: 3\n";

/// A host whose creates succeed and whose starts of replica 1 and replica 2
/// answer `start_one` and `start_two`. The start URL carries the replica name,
/// so each replica fails with its own code.
fn host_failing_starts(start_one: u16, start_two: u16) -> FakePodman {
	fake_podman::start(move |method, target| {
		if method == "GET" && target.contains("/containers/json") {
			return (200, "[]".to_string());
		}
		if method == "GET" && target.contains("/images/") && target.ends_with("/json") {
			return (200, format!(r#"{{"Id":"{CURRENT}"}}"#));
		}
		if method == "POST" && target.contains("/containers/proj-web-1/start") && start_one != 200 {
			return (start_one, r#"{"message":"start one refused"}"#.to_string());
		}
		if method == "POST" && target.contains("/containers/proj-web-2/start") && start_two != 200 {
			return (start_two, r#"{"message":"start two refused"}"#.to_string());
		}
		match method {
			"POST" => (200, "{}".to_string()),
			"DELETE" => (200, String::new()),
			_ => (404, r#"{"message":"not found"}"#.to_string()),
		}
	})
}

const WEB_TWO: &str =
	"services:\n  web:\n    image: alpine:latest\n    pull_policy: never\n    scale: 2\n";

/// `up_one_service` of a two-replica `web` whose replica 1 is stale.
async fn web_two_with_stale_replica_one(
	fake: &FakePodman,
	base: &std::path::Path,
) -> crate::error::Result<()> {
	let file = crate::parse_str(WEB_TWO).expect("parse");
	let held = HashMap::from([existing("proj-web-1", STALE)]);
	Engine::with_base_dir(fake.client(), "proj".into(), base.to_path_buf())
		.up_one_service(
			"web",
			&file,
			&std::iter::once("web".to_string()).collect(),
			&None,
			&held,
			false,
			false,
			true,
			&HashMap::new(),
		)
		.await
		.map(|_| ())
}

#[tokio::test]
async fn up_one_service_no_recreate_over_a_stale_container_keeps_it_by_name() {
	let base = tempfile::tempdir().expect("tempdir");
	let fake = host(Listing::new(Mutex::new("[]".to_string())));
	let file = crate::parse_str(WEB_ONE).expect("parse");
	let held = HashMap::from([existing("proj-web-1", STALE)]);

	let got = Engine::with_base_dir(fake.client(), "proj".into(), base.path().to_path_buf())
		.up_one_service(
			"web",
			&file,
			&std::iter::once("web".to_string()).collect(),
			&None,
			&held,
			true,
			false,
			true,
			&HashMap::new(),
		)
		.await
		.expect("up_one must succeed");

	assert!(
		!got.replaced,
		"--no-recreate keeps the stale container: {got:?}"
	);
	assert_eq!(got.kept, vec!["proj-web-1".to_string()]);
}

#[tokio::test]
async fn up_one_answers_replaced_for_a_changed_hash_and_created_without_a_container() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(WEB_ONE).expect("parse");
	let listing = Listing::new(Mutex::new("[]".to_string()));
	let fake = host(listing);
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), base.path().to_path_buf());
	let enabled = std::iter::once("web".to_string()).collect();

	let stale = HashMap::from([existing("proj-web-1", STALE)]);
	let replaced = engine
		.up_one_service(
			"web",
			&file,
			&enabled,
			&None,
			&stale,
			false,
			false,
			true,
			&HashMap::new(),
		)
		.await
		.expect("up_one must succeed");
	assert!(
		replaced.replaced && !replaced.created,
		"a changed hash is a replacement: {replaced:?}"
	);

	let created = engine
		.up_one_service(
			"web",
			&file,
			&enabled,
			&None,
			&HashMap::new(),
			false,
			false,
			true,
			&HashMap::new(),
		)
		.await
		.expect("up_one must succeed");
	assert!(
		created.created && !created.replaced,
		"no container is a creation: {created:?}"
	);
}

#[tokio::test]
async fn an_error_of_one_replica_is_returned_whatever_the_other_gave() {
	let base = tempfile::tempdir().expect("tempdir");
	let file = crate::parse_str(WEB_TWO).expect("parse");
	let listing = Listing::new(Mutex::new("[]".to_string()));
	let fake = host_with(listing, true);
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), base.path().to_path_buf());
	let enabled = std::iter::once("web".to_string()).collect();
	let held = HashMap::from([existing("proj-web-1", CURRENT)]);
	let result = engine
		.up_one_service(
			"web",
			&file,
			&enabled,
			&None,
			&held,
			true,
			false,
			true,
			&HashMap::new(),
		)
		.await;
	assert!(
		result.is_err(),
		"web-2's failed create must be returned, got {result:?}"
	);
}

#[tokio::test]
async fn up_one_service_forced_recreate_over_an_existing_container_is_replaced() {
	let base = tempfile::tempdir().expect("tempdir");
	let hashes = first_up(&crate::parse_str(WEB_ONE).expect("parse"), base.path()).await;
	let fake = host(Listing::new(Mutex::new("[]".to_string())));
	let held = HashMap::from([existing("proj-web-1", &hashes["proj-web-1"])]);

	let got = outcome_of(&fake, base.path(), WEB_ONE, &["web"], None, held, true).await;

	assert!(
		got.replaced && got.kept.is_empty(),
		"forced recreate replaces: {got:?}"
	);
}

#[tokio::test]
async fn up_one_service_matching_hash_keeps_the_container_by_name() {
	let base = tempfile::tempdir().expect("tempdir");
	let hashes = first_up(&crate::parse_str(WEB_ONE).expect("parse"), base.path()).await;
	let fake = host(Listing::new(Mutex::new("[]".to_string())));
	let held = HashMap::from([existing("proj-web-1", &hashes["proj-web-1"])]);

	let got = outcome_of(&fake, base.path(), WEB_ONE, &["web"], None, held, false).await;

	assert!(
		!got.replaced && !got.created,
		"an unchanged container is kept: {got:?}"
	);
	assert_eq!(
		got.kept,
		vec!["proj-web-1".to_string()],
		"kept by container name"
	);
}

#[tokio::test]
async fn up_one_service_outside_the_profiles_or_the_targets_has_the_default_outcome() {
	let base = tempfile::tempdir().expect("tempdir");
	let fake = host(Listing::new(Mutex::new("[]".to_string())));

	let inactive = outcome_of(
		&fake,
		base.path(),
		WEB_ONE,
		&[],
		None,
		HashMap::new(),
		false,
	)
	.await;
	assert_eq!(inactive, Default::default(), "inactive profile");

	let untargeted = outcome_of(
		&fake,
		base.path(),
		WEB_ONE,
		&["web"],
		Some(&["fpm"]),
		HashMap::new(),
		false,
	)
	.await;
	assert_eq!(untargeted, Default::default(), "outside the target set");
	assert!(writes(&fake).is_empty(), "neither service is touched");
}

#[tokio::test]
async fn up_one_service_three_replicas_one_stale_replaces_one_and_keeps_two() {
	let base = tempfile::tempdir().expect("tempdir");
	let hashes = first_up(&crate::parse_str(WEB_THREE).expect("parse"), base.path()).await;
	let fake = host(Listing::new(Mutex::new("[]".to_string())));
	let held = HashMap::from([
		existing("proj-web-1", STALE),
		existing("proj-web-2", &hashes["proj-web-2"]),
		existing("proj-web-3", &hashes["proj-web-3"]),
	]);

	let got = outcome_of(&fake, base.path(), WEB_THREE, &["web"], None, held, false).await;

	assert!(got.replaced, "the stale replica is replaced: {got:?}");
	assert_eq!(
		got.kept,
		vec!["proj-web-2".to_string(), "proj-web-3".to_string()],
		"the two matching replicas are kept, in replica order"
	);
}

#[tokio::test]
async fn two_failing_replicas_return_the_lowest_index_error() {
	let base = tempfile::tempdir().expect("tempdir");
	// Replica 1's start is refused with 500 and replica 2's with 503. Replica 1
	// is the lower index, so its 500 is the answer.
	let fake = host_failing_starts(500, 503);

	let result = web_two_with_stale_replica_one(&fake, base.path()).await;

	match result {
		Err(crate::error::ComposeError::Podman(e)) => {
			assert!(e.is_status(500), "replica 1's 500 wins: {e:?}");
		}
		other => panic!("expected replica 1's 500, got {other:?}"),
	}
}

#[tokio::test]
async fn every_replica_is_awaited_before_the_error_returns() {
	let base = tempfile::tempdir().expect("tempdir");
	// Replica 1's start is refused and replica 2 starts fine: the error returns,
	// and replica 2 was still started.
	let fake = host_failing_starts(500, 200);

	let result = web_two_with_stale_replica_one(&fake, base.path()).await;

	assert!(result.is_err(), "the refused create is returned");
	let creates = writes(&fake)
		.iter()
		.filter(|r| r.contains("/containers/create"))
		.count();
	assert_eq!(
		creates,
		2,
		"both replicas were created, not cancelled: {:?}",
		writes(&fake)
	);
	assert!(
		writes(&fake)
			.iter()
			.any(|r| r.contains("/containers/proj-web-2/start")),
		"replica 2 was still started, so the failure did not cancel it"
	);
}

/// A stale replica is replaced and an absent one is created: the service reports
/// both facts and keeps none.
#[tokio::test]
async fn up_one_service_with_one_stale_and_one_absent_replica_replaces_and_creates() {
	let base = tempfile::tempdir().expect("tempdir");
	let fake = host(Listing::new(Mutex::new("[]".to_string())));
	let held = HashMap::from([existing("proj-web-1", STALE)]);

	let got = outcome_of(&fake, base.path(), WEB_TWO, &["web"], None, held, false).await;

	assert!(
		got.replaced && got.created && got.kept.is_empty(),
		"{got:?}"
	);
}
