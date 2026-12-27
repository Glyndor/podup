use crate::engine::Engine;

/// Create body of a one-service `up` against a fake daemon whose `/info`
/// answers with `info`.
#[cfg(unix)]
async fn create_body_with_info(info: &'static str, devices: &str) -> serde_json::Value {
	let fake = crate::engine::fake_podman::start(move |method, target| {
		if method == "GET" && target.ends_with("/info") {
			(200, info.to_string())
		} else if method == "GET" && target.contains("/containers/json") {
			(200, "[]".to_string())
		} else if method == "POST" && target.contains("/images/pull") {
			(200, String::new())
		} else if method == "POST" && target.contains("/containers/create") {
			(200, "{}".to_string())
		} else if method == "POST" && target.contains("/start") {
			(200, String::new())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let e = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let file = crate::parse_str(&format!(
		"services:\n  web:\n    image: img\n    devices: [{devices}]\n"
	))
	.unwrap();
	e.up_with_options(&file, false, &[], &[], false, false, false, false)
		.await
		.expect("up must succeed");
	let reqs = fake.requests.lock().unwrap();
	let bodies = fake.bodies.lock().unwrap();
	let body = reqs
		.iter()
		.zip(bodies.iter())
		.find(|(r, _)| r.contains("/containers/create"))
		.map(|(_, b)| b)
		.expect("a create request");
	serde_json::from_slice(body).unwrap()
}

/// A daemon that reports itself rootless gets the same body: the permission rides
/// in the device path, and no cgroup rule is derived from it.
#[cfg(unix)]
#[tokio::test]
async fn a_device_permission_is_sent_in_the_path_on_a_rootless_daemon_too() {
	let info = r#"{"host":{"security":{"rootless":true}}}"#;
	for perm in ["r", "rw", "rwm", "mrw"] {
		let entry = format!("/dev/null:/dev/null:{perm}");
		let body = create_body_with_info(info, &format!("\"{entry}\"")).await;
		assert_eq!(body["devices"].as_array().map(Vec::len), Some(1), "{perm}");
		assert_eq!(body["devices"][0]["path"], entry.as_str(), "{perm}");
		let rules = body.get("device_cgroup_rule");
		assert!(
			rules.is_none_or(|r| r.as_array().is_some_and(Vec::is_empty)),
			"{perm}: {rules:?}"
		);
	}
}

#[cfg(unix)]
#[tokio::test]
async fn rootful_daemon_gets_the_whole_device_entry_as_the_path() {
	let info = r#"{"host":{"security":{"rootless":false}}}"#;
	let body = create_body_with_info(info, "\"/dev/null:/dev/xvda\"").await;
	assert_eq!(body["devices"][0]["path"], "/dev/null:/dev/xvda");
}

#[cfg(unix)]
#[tokio::test]
async fn rootful_daemon_gets_the_permission_in_the_device_path_and_no_derived_rule() {
	let info = r#"{"host":{"security":{"rootless":false}}}"#;
	let body = create_body_with_info(info, "\"/dev/null:/dev/null:r\"").await;
	assert_eq!(body["devices"][0]["path"], "/dev/null:/dev/null:r");
	let rules = body.get("device_cgroup_rule");
	assert!(
		rules.is_none_or(|r| r.as_array().is_some_and(Vec::is_empty)),
		"{rules:?}"
	);
}

#[cfg(unix)]
#[tokio::test]
async fn a_cdi_name_in_devices_is_sent_unchanged() {
	let info = r#"{"host":{"security":{"rootless":false}}}"#;
	let body = create_body_with_info(info, "\"nvidia.com/gpu=all\"").await;
	assert_eq!(body["devices"][0]["path"], "nvidia.com/gpu=all");
}
