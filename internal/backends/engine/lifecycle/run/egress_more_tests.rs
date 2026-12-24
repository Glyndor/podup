//! Run-path cases that do not fit in `egress_tests.rs`: an empty declaration under
//! `--no-deps`, names missing from the file, an ordinary mounted config, and a
//! failed resolution.

/// An empty declaration still generates a proxy, so `--no-deps` is refused for it.
#[test]
fn run_no_deps_refuses_an_empty_declaration() {
	let file = super::file("services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-egress: []\nnetworks:\n  inside:\n    internal: true\n");
	let err = super::super::refuse_without_proxy(&file, "app", true)
		.expect_err("the empty declaration has a proxy")
		.to_string();
	assert!(err.contains("--no-deps"), "{err}");
}

/// A name the file does not hold has an empty scope and leaves the generated configs out.
#[test]
fn a_name_missing_from_the_file_has_an_empty_scope_and_no_upload_of_the_rules() {
	let file = super::file(super::DECLARING);
	assert!(super::super::resolution_scope(&file, "ghost").is_empty());
	let upload = super::super::without_generated_configs(&file, "ghost");
	assert!(!upload.configs.contains_key("egress-app"));
	assert!(file.configs.contains_key("egress-app"));
}

/// An ordinary config is not a generated rules config, so it resolves no owner.
#[test]
fn a_one_off_mounting_an_ordinary_config_resolves_no_owner() {
	let file = super::file("services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - tcp: \"api.example.com:443\"\n  tool:\n    image: x\n    networks: [inside]\n    configs:\n      - ours\nconfigs:\n  ours:\n    content: keep\nnetworks:\n  inside:\n    internal: true\n");
	assert!(!super::super::resolution_scope(&file, "tool").contains("app"));
}

/// A failed resolution does not change the caller's file.
#[tokio::test]
async fn a_failed_resolution_leaves_the_callers_file_unchanged() {
	let file = super::file(super::NEVER_RESOLVED);
	let before = file.configs["egress-app"].content.clone();
	assert!(super::super::resolved_for_run(&file, "app").await.is_err());
	assert_eq!(file.configs["egress-app"].content, before);
}

const TOOL_STEP_MOUNTS_TCP: &str = "services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - tcp: \"api.example.com:443\"\n  tool:\n    image: x\n    networks: [inside]\n    pre_start:\n      - image: y\n        configs: [egress-app]\nnetworks:\n  inside:\n    internal: true\n";

/// The owner of a config an init step of the one-off mounts joins the scope.
#[test]
fn the_owner_of_a_config_an_init_step_mounts_is_resolved() {
	let file = super::file(TOOL_STEP_MOUNTS_TCP);
	assert!(super::super::resolution_scope(&file, "tool").contains("app"));
}

/// The upload of that one-off carries the config the init step's create names.
#[test]
fn a_one_off_whose_init_step_mounts_a_generated_config_uploads_it() {
	let file = super::file(TOOL_STEP_MOUNTS_TCP);
	let upload = super::super::without_generated_configs(&file, "tool");
	assert!(upload.configs.contains_key("egress-app"));
}

/// And the rules it carries are the resolved ones, not the template.
#[tokio::test]
async fn a_one_off_whose_init_step_mounts_a_generated_config_uploads_the_resolved_rules() {
	let mut file = super::file(TOOL_STEP_MOUNTS_TCP);
	let scope = super::super::resolution_scope(&file, "tool");
	crate::compose::resolve_egress_targets_scoped_with(
		&mut file,
		&scope,
		std::time::Duration::from_secs(1),
		super::resolves_to("93.184.216.34"),
	)
	.await
	.expect("the lookup answers");
	let upload = super::super::without_generated_configs(&file, "tool");
	let text = upload.configs["egress-app"].content.clone().unwrap();
	assert!(
		text.contains("fixed 443 api.example.com 443 93.184.216.34"),
		"{text}"
	);
}

/// Run-level: every secret a create references, for a one-off whose init step mounts
/// the generated config, was uploaded by this run.
#[cfg(unix)]
#[tokio::test]
async fn a_run_whose_init_step_mounts_a_generated_config_uploads_every_secret_it_references() {
	let file = super::file("services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - host: example.com\n  tool:\n    image: x\n    networks: [inside]\n    pre_start:\n      - image: y\n        configs: [egress-app]\nnetworks:\n  inside:\n    internal: true\n");
	let fake = super::fresh_run_daemon();
	let engine = crate::engine::Engine::with_base_dir(
		fake.client(),
		"proj".into(),
		std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")),
	);
	engine
		.run(
			&file,
			"tool",
			crate::engine::RunOptions {
				detach: true,
				..Default::default()
			},
		)
		.await
		.unwrap_or_else(|e| panic!("the run starts: {e}: {:?}", fake.requests.lock().unwrap()));
	let requests = fake.requests.lock().unwrap().clone();
	let uploaded: Vec<String> = requests
		.iter()
		.filter(|r| r.starts_with("POST") && r.contains("/secrets/create?name="))
		.filter_map(|r| {
			r.split("name=")
				.nth(1)?
				.split('&')
				.next()
				.map(str::to_string)
		})
		.collect();
	let bodies = fake.bodies.lock().unwrap().clone();
	for (request, body) in requests.iter().zip(bodies.iter()) {
		if !(request.starts_with("POST") && request.contains("containers/create")) {
			continue;
		}
		let spec: serde_json::Value = serde_json::from_slice(body).expect("a JSON create body");
		for secret in spec["secrets"].as_array().into_iter().flatten() {
			let source = secret["Source"].as_str().unwrap_or_default();
			assert!(
				uploaded.iter().any(|name| name == source),
				"the create references secret '{source}', which this run did not upload: {uploaded:?}"
			);
		}
	}
}
