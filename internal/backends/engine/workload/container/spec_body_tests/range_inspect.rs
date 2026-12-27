//! A replaced container whose port inspect fails: the create stops with the
//! daemon's error and is not sent, since the range cannot be chosen against a
//! container that cannot be read.

use super::*;

/// The first inspect of `proj-web-1` finds the name free; every later one fails
/// with a server error. The port inspect is the later one, so the create is
/// refused there and never sent.
#[tokio::test]
#[cfg(unix)]
async fn a_failed_port_inspect_of_the_replaced_container_stops_the_create() {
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
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let mut engine = engine_for(&fake);
	// Without this the predecessor's volumes are inspected first, and that inspect
	// would fail before the port path is reached.
	engine.renew_anon_volumes = true;
	let file = crate::compose::parse_str(
		"services:\n  web:\n    image: example/web:1\n    ports:\n      - \"127.0.0.1:8000-8002:80\"\n",
	)
	.expect("compose must parse");
	let web = file.services.get("web").unwrap().clone();
	let err = engine
		.create_and_start(
			"proj-web-1",
			"web",
			&web,
			&file,
			true,
			&std::collections::BTreeMap::new(),
		)
		.await
		.expect_err("a port inspect that fails must fail the create");
	assert!(
		matches!(err, crate::error::ComposeError::Podman(_)),
		"the daemon's refusal is the error reported: {err}"
	);
	let requests = fake.requests.lock().unwrap().clone();
	assert!(
		!requests.iter().any(|r| r.contains("/containers/create")),
		"no create is sent after a failed inspect: {requests:?}"
	);
}
