//! In pod mode the pod publishes the ports, so a service's own host range claims
//! nothing and the replaced container is not inspected for its ports.

use super::*;

/// A pod project whose service names a host range: the create carries no port
/// mapping. The first inspect of `proj-web-1` finds the name free; a later one
/// fails, so a port inspect that the pod branch wrongly made would fail the create.
#[tokio::test]
#[cfg(unix)]
async fn a_host_range_in_pod_mode_publishes_nothing_and_inspects_nothing() {
	let inspects = std::sync::atomic::AtomicUsize::new(0);
	let fake = fake_podman::start(move |method, target| {
		if method == "GET" && target.ends_with("/containers/proj-web-1/json") {
			if inspects.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
				(404, r#"{"message":"no such container"}"#.to_string())
			} else {
				(500, r#"{"message":"inspect refused"}"#.to_string())
			}
		} else if method == "GET" && target.contains("/containers/json") {
			(200, "[]".to_string())
		} else if method == "POST" && target.contains("/containers/create") {
			(200, r#"{"Id":"abc","Warnings":[]}"#.to_string())
		} else if method == "POST" && target.contains("/start") {
			(200, String::new())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let mut engine = engine_for(&fake);
	engine.renew_anon_volumes = true;
	let file = crate::compose::parse_str(
		"x-podman-pod: true\nservices:\n  web:\n    image: example/web:1\n    ports:\n      - \"127.0.0.1:8000-8002:80\"\n",
	)
	.expect("compose must parse");
	let web = file.services.get("web").unwrap().clone();
	engine
		.create_and_start(
			"proj-web-1",
			"web",
			&web,
			&file,
			true,
			&std::collections::BTreeMap::new(),
		)
		.await
		.expect("in pod mode the create must not inspect the replaced container's ports");
	let bodies = fake.bodies.lock().unwrap().clone();
	let body = decode_create_body(&bodies);
	assert!(
		body["portmappings"].as_array().is_none_or(Vec::is_empty),
		"the pod publishes the ports, not the member: {body}"
	);
}
