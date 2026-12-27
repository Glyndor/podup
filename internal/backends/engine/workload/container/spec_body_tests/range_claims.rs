//! The host ports a one-off run takes from a range stay taken once its create
//! succeeds, so a replica of the same run gets another port of the range.

use super::*;

/// A one-off whose create succeeds keeps the port it took from the range, and the
/// replica created after it takes a different one.
#[tokio::test]
#[cfg(unix)]
async fn a_created_one_off_keeps_its_port_and_the_replica_takes_another() {
	let held = std::net::TcpListener::bind("127.0.0.1:0").expect("a loopback port");
	let first = held.local_addr().expect("address").port();
	drop(held);
	let fake = fake_podman::start(|method, target| {
		if method == "GET" && target.contains("/json") {
			(404, r#"{"message":"no such container"}"#.to_string())
		} else if method == "POST" && target.contains("/containers/create") {
			(200, r#"{"Id":"abc","Warnings":[]}"#.to_string())
		} else {
			(200, String::new())
		}
	});
	let engine = engine_for(&fake);
	let file = crate::compose::parse_str(&format!(
		"services:\n  web:\n    image: example/web:1\n    ports:\n      - \"127.0.0.1:{first}-{}:80\"\n",
		first + 2
	))
	.expect("compose must parse");
	let web = file.services.get("web").unwrap().clone();
	let env = std::collections::BTreeMap::new();
	engine
		.create_container("proj-run-1", "web", &web, &file, &env, true)
		.await
		.expect("the one-off is created");
	engine
		.create_and_start("proj-web-1", "web", &web, &file, false, &env)
		.await
		.expect("the replica is created");
	let bodies = fake.bodies.lock().unwrap().clone();
	let creates: Vec<serde_json::Value> = bodies
		.iter()
		.filter(|b| !b.is_empty())
		.map(|b| serde_json::from_slice(b).expect("a create body is JSON"))
		.collect();
	assert_eq!(
		creates.len(),
		2,
		"one create for the one-off, one for the replica"
	);
	let port = |body: &serde_json::Value| {
		body["portmappings"][0]["host_port"]
			.as_u64()
			.expect("a create of a range publishes one host port")
	};
	let (one_off, replica) = (port(&creates[0]), port(&creates[1]));
	let range = u64::from(first)..=u64::from(first) + 2;
	assert!(range.contains(&one_off), "{one_off} is outside the range");
	assert!(range.contains(&replica), "{replica} is outside the range");
	assert_ne!(one_off, replica, "the replica took the one-off's port");
}
