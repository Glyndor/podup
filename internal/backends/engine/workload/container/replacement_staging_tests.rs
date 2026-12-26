//! A replacement whose staging name is taken, and a leftover the daemon refuses
//! to remove, fail before anything is removed under the staging name.

use super::tests::request_position;

/// A replacement whose staging name is held by a container of another project
/// leaves that container alone: nothing is removed under the staging name, and the
/// create the daemon refuses fails the replacement.
#[cfg(unix)]
#[tokio::test]
async fn a_replacement_whose_staging_name_another_project_holds_removes_nothing() {
	use crate::engine::Engine;
	let fake = crate::engine::fake_podman::start(|method, target| {
		if method == "GET" && target.contains("/containers/proj-web-1/json") {
			(
				200,
				r#"{"Mounts":[],"Config":{"Labels":{"podup.project":"proj"}}}"#.to_string(),
			)
		} else if method == "GET" && target.contains("/containers/proj-web-1-podup-new/json") {
			(
				200,
				r#"{"Mounts":[],"Config":{"Labels":{"podup.project":"other"}}}"#.to_string(),
			)
		} else if method == "POST" && target.contains("/containers/create") {
			(409, r#"{"message":"name already in use"}"#.to_string())
		} else if method == "DELETE" || target.contains("/stop") || target.contains("/rename") {
			(200, String::new())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let e = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let file = crate::parse_str("services:\n  web:\n    image: img\n").unwrap();
	e.create_and_start(
		"proj-web-1",
		"web",
		&file.services["web"],
		&file,
		true,
		&std::collections::BTreeMap::new(),
	)
	.await
	.expect_err("the create under the held staging name is refused");
	let requests = fake.requests.lock().unwrap().clone();
	assert!(
		!requests.iter().any(|r| r.starts_with("DELETE ")),
		"no container of another project is removed: {requests:?}"
	);
	let create = request_position(&requests, "/containers/create");
	let bodies = fake.bodies.lock().unwrap().clone();
	let body: serde_json::Value =
		serde_json::from_slice(&bodies[create]).expect("the create carries a JSON body");
	assert_eq!(body["name"], "proj-web-1-podup-new", "{requests:?}");
}

/// A staged container of this project that the daemon refuses to remove fails the
/// replacement before anything is created: only a removal that answers not found
/// is passed over.
#[cfg(unix)]
#[tokio::test]
async fn a_leftover_the_daemon_refuses_to_remove_fails_the_replacement_before_the_create() {
	use crate::engine::Engine;
	let fake = crate::engine::fake_podman::start(|method, target| {
		if method == "GET"
			&& (target.contains("/containers/proj-web-1/json")
				|| target.contains("/containers/proj-web-1-podup-new/json"))
		{
			(
				200,
				r#"{"Mounts":[],"Config":{"Labels":{"podup.project":"proj"}}}"#.to_string(),
			)
		} else if method == "DELETE" {
			(500, r#"{"message":"removal refused"}"#.to_string())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let e = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let file = crate::parse_str("services:\n  web:\n    image: img\n").unwrap();
	e.create_and_start(
		"proj-web-1",
		"web",
		&file.services["web"],
		&file,
		true,
		&std::collections::BTreeMap::new(),
	)
	.await
	.expect_err("a leftover that cannot be removed fails the replacement");
	let requests = fake.requests.lock().unwrap().clone();
	assert!(
		requests
			.iter()
			.any(|r| r.starts_with("DELETE ") && r.contains("/containers/proj-web-1-podup-new")),
		"{requests:?}"
	);
	assert!(
		!requests
			.iter()
			.any(|r| r.starts_with("POST ") && r.contains("/containers/create")),
		"no create follows a refused removal: {requests:?}"
	);
}
