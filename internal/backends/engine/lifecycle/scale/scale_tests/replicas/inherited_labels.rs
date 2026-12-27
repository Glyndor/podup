use super::super::*;

/// A container started by hand from an image podup built carries the image's
/// `podup.service` label and no `podup.config-hash`. Scale-down of `web` to zero
/// replicas does not stop or remove it.
#[tokio::test]
#[cfg(unix)]
async fn scale_down_leaves_a_container_that_only_inherited_the_service_label() {
	let listed = r#"[{"Id":"abc","Names":["/keepme"],"Image":"app-web:latest","ImageID":"sha256:x","State":"running","Labels":{"podup.project":"proj","podup.service":"web"}}]"#;
	let entries: Vec<crate::libpod::types::container::ContainerListEntry> =
		serde_json::from_str(listed).unwrap();
	let fake = fake_podman::start(|_, _| (404, r#"{"message":"not found"}"#.to_string()));
	let e = engine_with(fake.client(), "proj");
	let existing = crate::engine::lifecycle::ExistingContainer::snapshot(&entries);
	e.remove_surplus_replicas(
		"web",
		&crate::compose::types::Service::default(),
		0,
		&existing,
	)
	.await
	.expect("nothing of the service is surplus");
	let touched: Vec<String> = fake
		.requests
		.lock()
		.unwrap()
		.iter()
		.filter(|r| r.contains("keepme"))
		.cloned()
		.collect();
	assert!(
		touched.is_empty(),
		"an inherited-only container was stopped or removed: {touched:?}"
	);
}
