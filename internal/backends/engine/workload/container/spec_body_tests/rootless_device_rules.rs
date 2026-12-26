//! A rootless daemon still receives the `device_cgroup_rules:` a file names.

use super::*;

/// The explicit rule of a service is sent in the create body on a daemon that
/// reports itself rootless.
#[tokio::test]
#[cfg(unix)]
async fn an_explicit_cgroup_rule_is_sent_on_a_rootless_daemon() {
	let fake = fake_podman::start(|method, target| {
		if method == "GET" && target.ends_with("/info") {
			(
				200,
				r#"{"host":{"security":{"rootless":true}}}"#.to_string(),
			)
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
	let engine = engine_for(&fake);
	let file = crate::compose::parse_str(
		"services:\n  web:\n    image: example/web:1\n    device_cgroup_rules: [\"c 1:3 rwm\"]\n",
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
		.expect("create_and_start must succeed against the fake socket");
	let bodies = fake.bodies.lock().unwrap().clone();
	let body = decode_create_body(&bodies);
	let rule = &body["device_cgroup_rule"][0];
	assert_eq!(rule["allow"], true, "{body}");
	assert_eq!(rule["type"], "c", "{body}");
	assert_eq!(rule["major"], 1, "{body}");
	assert_eq!(rule["minor"], 3, "{body}");
	assert_eq!(rule["access"], "rwm", "{body}");
}
