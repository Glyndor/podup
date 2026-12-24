//! The hardened profile on the wire: the keys it filled are on the create
//! body the engine sends, at the value the profile settled on.
use super::*;

#[tokio::test]
#[cfg(unix)]
async fn the_hardened_profile_fills_the_spec() {
	let fake = fake_routing();
	let engine = engine_for(&fake);

	let compose = "services:\n  web:\n    image: alpine\n    x-podup-profile: hardened\n    networks: [front]\nnetworks:\n  front:\n";
	let file = crate::compose::parse_str(compose).expect("compose must parse");
	let service = file
		.services
		.get("web")
		.expect("the fixture declares `web`")
		.clone();

	let env = crate::engine::container::effective_env(&service, &std::env::temp_dir(), &[])
		.expect("the environment resolves");
	engine
		.create_and_start("proj-web-1", "web", &service, &file, true, &env)
		.await
		.expect("create_and_start must succeed against the fake socket");

	let body = decode_create_body(&fake.bodies.lock().unwrap().clone());
	assert_eq!(body["cap_drop"], serde_json::json!(["ALL"]));
	assert_eq!(body["read_only_filesystem"], serde_json::json!(true));
	assert_eq!(body["init"], serde_json::json!(true));
	assert_eq!(body["no_new_privileges"], serde_json::json!(true));
	assert_eq!(body["restart_policy"], serde_json::json!("on-failure"));
	assert_eq!(body["restart_tries"], serde_json::json!(3));
	assert_eq!(
		body["resource_limits"]["memory"]["limit"],
		serde_json::json!(512 * 1024 * 1024)
	);
	assert_eq!(
		body["resource_limits"]["memory"]["swap"],
		serde_json::json!(512 * 1024 * 1024)
	);
	assert_eq!(
		body["resource_limits"]["pids"]["limit"],
		serde_json::json!(256)
	);
	assert_eq!(
		body["resource_limits"]["cpu"]["quota"],
		serde_json::json!(100_000)
	);
	// The tmpfs the profile mounts at /tmp.
	let mounts = body["mounts"].as_array().expect("mounts is a list");
	assert!(
		mounts.iter().any(|m| {
			m["destination"] == serde_json::json!("/tmp")
				&& m["options"].as_array().is_some_and(|o| {
					["size=64m", "nosuid", "nodev"]
						.iter()
						.all(|want| o.contains(&serde_json::json!(want)))
				})
		}),
		"the /tmp tmpfs is missing: {mounts:?}"
	);
}
