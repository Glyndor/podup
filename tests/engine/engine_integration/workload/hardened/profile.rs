//! The hardened profile on a real daemon: its limits and security settings
//! are present on the running container.
use super::*;

/// The `HostConfig` of a running container.
async fn host_config(client: &Client, name: &str) -> serde_json::Value {
	let path = format!("/v6.2.0/libpod/containers/{name}/json");
	let v: serde_json::Value = client.get_json(&path).await.expect("inspect");
	v.get("HostConfig").cloned().expect("HostConfig present")
}

#[tokio::test]
async fn the_hardened_profile_is_in_effect_on_the_running_container() {
	let client = match podman().await {
		Some(c) => c,
		None => return,
	};
	let unique = tempfile::Builder::new()
		.prefix("podup-profile-")
		.tempdir()
		.unwrap();
	let project = format!(
		"{}-hardened",
		unique.path().file_name().unwrap().to_str().unwrap()
	);
	let engine_client = podman().await.expect("podman is reachable: checked above");
	let engine = Engine::new(engine_client, project.clone());
	let file = parse_str(
		"services:\n  web:\n    image: alpine:latest\n    command: [\"sleep\", \"infinity\"]\n    x-podup-profile: hardened\n    networks: [front]\nnetworks:\n  front:\n",
	)
	.expect("the fixture parses");
	engine.up(&file).await.expect("up must succeed");
	let container = format!("{project}-web-1");
	let inspect: serde_json::Value = client
		.get_json(&format!("/v6.2.0/libpod/containers/{container}/json"))
		.await
		.expect("inspect");
	let host = host_config(&client, &container).await;
	let effective_caps = inspect.get("EffectiveCaps").cloned();
	let cleanup = engine.down(&file).await;
	assert!(cleanup.is_ok(), "cleanup failed");

	assert_eq!(host.get("Memory").and_then(|v| v.as_i64()), Some(512 << 20));
	assert_eq!(
		host.get("MemorySwap").and_then(|v| v.as_i64()),
		Some(512 << 20)
	);
	assert_eq!(host.get("PidsLimit").and_then(|v| v.as_i64()), Some(256));
	assert_eq!(
		host.get("NanoCpus").and_then(|v| v.as_i64()),
		Some(1_000_000_000)
	);
	assert_eq!(
		host.get("ReadonlyRootfs").and_then(|v| v.as_bool()),
		Some(true)
	);
	assert!(effective_caps
		.as_ref()
		.is_none_or(|v| v.as_array().is_none_or(Vec::is_empty)));
	assert_eq!(host.get("Init").and_then(|v| v.as_bool()), Some(true));
	assert!(host
		.get("SecurityOpt")
		.and_then(|v| v.as_array())
		.is_some_and(|options| options.iter().any(|v| v
			.as_str()
			.is_some_and(|s| s.starts_with("no-new-privileges")))));
	let restart = host.get("RestartPolicy").expect("RestartPolicy present");
	assert_eq!(
		restart.get("Name").and_then(|v| v.as_str()),
		Some("on-failure")
	);
	assert_eq!(
		restart.get("MaximumRetryCount").and_then(|v| v.as_i64()),
		Some(3)
	);
	assert!(host
		.get("Tmpfs")
		.and_then(|v| v.as_object())
		.is_some_and(|tmpfs| tmpfs.contains_key("/tmp")));
}
