//! A one-off of a declaring service is started with its proxy, and `--no-deps`
//! is refused for it.

use super::refuse_without_proxy;
use crate::compose::types::ComposeFile;
use crate::engine::lifecycle::targets::expand_targets;
use crate::error::ComposeError;
use crate::parse_str;

fn file(yaml: &str) -> ComposeFile {
	let mut file = parse_str(yaml).unwrap();
	crate::compose::normalize_default_network(&mut file);
	crate::compose::egress::add_proxies(&mut file).unwrap();
	file
}

const DECLARING: &str = "services:
  app:
    image: x
    networks: [inside]
    x-podup-egress:
      - host: example.com
  plain:
    image: x
networks:
  inside:
    internal: true
";

#[test]
fn no_deps_is_refused_for_a_declaring_service() {
	let file = file(DECLARING);
	let err = refuse_without_proxy(&file, "app", true).expect_err("the proxy would not start");
	let msg = err.to_string();
	assert!(msg.contains("'app'"), "{msg}");
	assert!(msg.contains("--no-deps"), "{msg}");
}

#[test]
fn deps_are_kept_for_a_declaring_service_and_its_proxy_is_in_them() {
	let file = file(DECLARING);
	refuse_without_proxy(&file, "app", false).unwrap();
	let deps = expand_targets(&file, &["app".to_string()], false).unwrap_or_default();
	assert!(deps.contains("app-egress"), "{deps:?}");
}

#[test]
fn no_deps_is_allowed_for_a_service_without_a_declaration() {
	let file = file(DECLARING);
	refuse_without_proxy(&file, "plain", true).unwrap();
}

#[test]
fn the_one_off_upload_leaves_out_the_generated_rules_and_keeps_the_rest() {
	let file = file(
		"services:
  app:
    image: x
    networks: [inside]
    x-podup-egress:
      - tcp: \"api.example.com:443\"
    configs:
      - ours
  plain:
    image: x
networks:
  inside:
    internal: true
configs:
  ours:
    content: keep me
",
	);
	let upload = super::without_generated_configs(&file, "plain");
	assert!(
		!upload.configs.contains_key("egress-app"),
		"the generated rules are not uploaded"
	);
	assert!(
		upload.configs.contains_key("ours"),
		"an ordinary config is still uploaded"
	);
	assert!(
		file.configs.contains_key("egress-app"),
		"the file itself is unchanged"
	);
}

#[test]
fn a_one_off_of_the_generated_proxy_uploads_its_rules_config() {
	let file = file(
		"services:
  app:
    image: x
    networks: [inside]
    x-podup-egress:
      - host: example.com
networks:
  inside:
    internal: true
",
	);
	let upload = super::without_generated_configs(&file, "app-egress");
	assert!(
		upload.configs.contains_key("egress-app"),
		"the proxy's own rules are uploaded"
	);
}

#[tokio::test]
async fn an_inactive_declaration_is_not_looked_up_for_a_selected_service() {
	let mut file = file(
		"services:
  app:
    image: x
    profiles: [debug]
    networks: [inside]
    x-podup-egress:
      - tcp: \"never.invalid:443\"
  plain:
    image: x
networks:
  inside:
    internal: true
",
	);
	let active = crate::engine::project::profiles::active_profiles_set(&[]);
	let enabled = crate::engine::project::profiles::enabled_profile_services(
		&file,
		&active,
		&["plain".to_string()],
	);
	assert!(!enabled.contains("app"), "{enabled:?}");
	crate::compose::resolve_egress_targets_for(&mut file, &enabled)
		.await
		.expect("the inactive declaration is not looked up");
}

#[test]
fn every_owners_generated_configs_are_left_out_of_a_plain_one_off() {
	let file = file(
		"services:
  app:
    image: x
    networks: [inside]
    x-podup-egress:
      - tcp: \"api.example.com:443\"
  web:
    image: x
    networks: [inside]
    x-podup-egress:
      - host: example.org
  plain:
    image: x
networks:
  inside:
    internal: true
configs:
  ours:
    content: keep me
",
	);
	let upload = super::without_generated_configs(&file, "plain");
	assert!(!upload.configs.contains_key("egress-app"));
	assert!(!upload.configs.contains_key("egress-web"));
	assert!(upload.configs.contains_key("ours"));
	assert!(file.configs.contains_key("egress-app") && file.configs.contains_key("egress-web"));
}

const TCP_APP: &str = "services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - tcp: \"api.example.com:443\"\nnetworks:\n  inside:\n    internal: true\n";

fn resolves_to(
	address: &str,
) -> impl Fn(String, u16) -> std::future::Ready<std::io::Result<Vec<std::net::IpAddr>>> {
	let ip: std::net::IpAddr = address.parse().unwrap();
	move |_host: String, _port: u16| std::future::ready(Ok(vec![ip]))
}

fn scope_of(services: &[&str]) -> std::collections::HashSet<String> {
	services.iter().map(|s| s.to_string()).collect()
}

#[test]
fn the_scope_of_the_resolution_is_the_one_offs_own_service() {
	let file = file(DECLARING);
	assert_eq!(super::resolution_scope(&file, "app"), scope_of(&["app"]));
}

#[test]
fn the_scope_of_a_one_off_of_the_proxy_is_its_owner() {
	let file = file(DECLARING);
	assert_eq!(
		super::resolution_scope(&file, "app-egress"),
		scope_of(&["app"])
	);
}

#[tokio::test]
async fn the_rules_of_the_one_off_carry_the_resolved_addresses() {
	let mut file = file(TCP_APP);
	let scope = super::resolution_scope(&file, "app");
	crate::compose::resolve_egress_targets_scoped_with(
		&mut file,
		&scope,
		std::time::Duration::from_secs(1),
		resolves_to("93.184.216.34"),
	)
	.await
	.expect("the lookup answers");
	let text = file.configs["egress-app"].content.clone().unwrap();
	assert!(
		text.contains("fixed 443 api.example.com 443 93.184.216.34"),
		"{text}"
	);
}

#[tokio::test]
async fn the_run_looks_up_only_its_own_names_and_its_owners() {
	let mut file = file(
		"services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - tcp: \"api.example.com:443\"\n  other:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - tcp: \"other.example.com:443\"\nnetworks:\n  inside:\n    internal: true\n",
	);
	let before = file.configs["egress-other"].content.clone();
	let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
	let seen = asked.clone();
	let lookup = move |host: String, _port: u16| {
		seen.lock().unwrap().push(host);
		std::future::ready(Ok::<Vec<std::net::IpAddr>, std::io::Error>(vec![
			"93.184.216.34".parse().unwrap(),
		]))
	};
	let scope = super::resolution_scope(&file, "app");
	crate::compose::resolve_egress_targets_scoped_with(
		&mut file,
		&scope,
		std::time::Duration::from_secs(1),
		lookup,
	)
	.await
	.expect("the lookup answers");
	assert_eq!(*asked.lock().unwrap(), ["api.example.com."]);
	assert_eq!(file.configs["egress-other"].content, before);
}

#[tokio::test]
async fn a_name_that_does_not_resolve_stops_the_run_with_its_error() {
	let mut file = file(TCP_APP);
	let scope = super::resolution_scope(&file, "app");
	let lookup = |_host: String, _port: u16| {
		std::future::ready(Err::<Vec<std::net::IpAddr>, std::io::Error>(
			std::io::Error::other("no such host"),
		))
	};
	let err = crate::compose::resolve_egress_targets_scoped_with(
		&mut file,
		&scope,
		std::time::Duration::from_secs(1),
		lookup,
	)
	.await
	.expect_err("the name does not resolve")
	.to_string();
	assert!(err.contains("api.example.com"), "{err}");
}

#[tokio::test]
async fn run_no_deps_of_a_declaring_service_is_refused_before_transport() {
	let file = file(DECLARING);
	let engine = crate::engine::Engine::with_base_dir(
		crate::libpod::Client::closed_for_preflight(),
		"probe".into(),
		std::env::temp_dir(),
	)
	.with_run_overrides(crate::engine::RunOverrides {
		no_deps: true,
		..Default::default()
	});
	let result = engine
		.run(&file, "app", crate::engine::RunOptions::default())
		.await;
	assert!(
		matches!(&result, Err(ComposeError::Unsupported(msg)) if msg.contains("--no-deps")),
		"{result:?}"
	);
}

#[tokio::test]
async fn a_one_off_of_the_generated_proxy_uploads_the_resolved_rules() {
	let mut file = file(TCP_APP);
	let scope = super::resolution_scope(&file, "app-egress");
	crate::compose::resolve_egress_targets_scoped_with(
		&mut file,
		&scope,
		std::time::Duration::from_secs(1),
		resolves_to("93.184.216.34"),
	)
	.await
	.expect("the lookup answers");
	let upload = super::without_generated_configs(&file, "app-egress");
	let text = upload.configs["egress-app"].content.clone().unwrap();
	assert!(
		text.contains("fixed 443 api.example.com 443 93.184.216.34"),
		"{text}"
	);
}

#[tokio::test]
async fn a_one_off_of_the_generated_proxy_keeps_only_its_own_config() {
	let mut file = file(
		"services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - tcp: \"api.example.com:443\"\n  web:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - host: example.org\nnetworks:\n  inside:\n    internal: true\n",
	);
	let scope = super::resolution_scope(&file, "app-egress");
	crate::compose::resolve_egress_targets_scoped_with(
		&mut file,
		&scope,
		std::time::Duration::from_secs(1),
		resolves_to("93.184.216.34"),
	)
	.await
	.expect("the lookup answers");
	let upload = super::without_generated_configs(&file, "app-egress");
	let text = upload.configs["egress-app"].content.clone().unwrap();
	assert!(
		text.contains("fixed 443 api.example.com 443 93.184.216.34"),
		"{text}"
	);
	assert!(
		!upload.configs.contains_key("egress-web"),
		"another owner's template is left out"
	);
}

const NEVER_RESOLVED: &str = "services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - tcp: \"never-resolved.invalid:443\"\n  plain:\n    image: x\nnetworks:\n  inside:\n    internal: true\n";

#[tokio::test]
async fn the_run_resolves_its_own_name_and_reports_the_resolver_error() {
	let file = file(NEVER_RESOLVED);
	let err = super::resolved_for_run(&file, "app")
		.await
		.expect_err("the name does not resolve")
		.to_string();
	assert!(err.contains("never-resolved.invalid"), "{err}");
}

#[tokio::test]
async fn a_plain_run_looks_nothing_up_and_keeps_the_template() {
	let file = file(NEVER_RESOLVED);
	let resolved = super::resolved_for_run(&file, "plain")
		.await
		.expect("no name of the selected service is looked up");
	assert_eq!(
		resolved.configs["egress-app"].content,
		file.configs["egress-app"].content
	);
}

#[test]
fn an_owner_one_off_uploads_without_its_own_rules() {
	let file = file(DECLARING);
	let upload = super::without_generated_configs(&file, "app");
	assert!(!upload.configs.contains_key("egress-app"));
	assert!(file.configs.contains_key("egress-app"));
}

/// A daemon that answers a fresh project's run: nothing exists yet, and the create
/// answers with an id.
#[cfg(unix)]
fn fresh_run_daemon() -> crate::engine::fake_podman::FakePodman {
	let started = std::sync::atomic::AtomicBool::new(false);
	crate::engine::fake_podman::start(move |method, target| {
		if let Some(answer) = crate::engine::fake_podman::proxy_answer(method, target, &started) {
			return answer;
		}
		if method == "POST" && target.contains("/wait") {
			// A step's container exits with status 0.
			(200, "0".to_string())
		} else if method == "GET"
			&& (target.contains("/networks/json") || target.contains("/containers/json"))
		{
			(200, "[]".to_string())
		} else if method == "GET" && target.contains("/images/") && target.ends_with("/json") {
			(200, r#"{"Id":"sha256:x","RepoDigests":[]}"#.to_string())
		} else if method == "GET"
			&& (target.contains("/secrets/")
				|| target.contains("/containers/") && target.contains("/json"))
		{
			(404, r#"{"message":"not found"}"#.to_string())
		} else if method == "POST" && target.contains("containers/create") {
			(201, r#"{"Id":"abc123"}"#.to_string())
		} else {
			(200, "{}".to_string())
		}
	})
}

/// Every secret a create references must be one this run uploaded, as libpod
/// refuses a create whose secret does not exist.
#[cfg(unix)]
#[tokio::test]
async fn a_run_uploads_every_secret_its_container_references() {
	let file = file(DECLARING);
	let fake = fresh_run_daemon();
	let engine = crate::engine::Engine::with_base_dir(
		fake.client(),
		"proj".into(),
		std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")),
	);
	engine
		.run(
			&file,
			"app",
			crate::engine::RunOptions {
				detach: true,
				..Default::default()
			},
		)
		.await
		.unwrap_or_else(|e| panic!("the run starts: {e}: {:?}", fake.requests.lock().unwrap()));
	let requests = fake.requests.lock().unwrap().clone();
	let bodies = fake.bodies.lock().unwrap().clone();
	let uploaded: Vec<String> = requests
		.iter()
		.filter(|r| r.starts_with("POST") && r.contains("/secrets/create?name="))
		.filter_map(|r| {
			let name = r.split("name=").nth(1)?;
			Some(name.split('&').next()?.to_string())
		})
		.collect();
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

/// A one-off of a service that mounts a generated rules config, with no dependencies,
/// on a fresh project: the upload must carry the config the create references.
#[cfg(unix)]
#[tokio::test]
async fn a_one_off_that_mounts_a_generated_config_uploads_it() {
	let file = file(
		"services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - host: example.com\n  tool:\n    image: x\n    networks: [inside]\n    configs:\n      - egress-app\nnetworks:\n  inside:\n    internal: true\n",
	);
	let fake = fresh_run_daemon();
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

const TOOL_MOUNTS_TCP: &str = "services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - tcp: \"api.example.com:443\"\n  tool:\n    image: x\n    networks: [inside]\n    configs:\n      - egress-app\nnetworks:\n  inside:\n    internal: true\n";

/// The owner of a generated config the one-off mounts joins the resolution scope.
#[test]
fn the_owner_of_a_config_the_one_off_mounts_is_resolved() {
	let file = file(TOOL_MOUNTS_TCP);
	assert!(super::resolution_scope(&file, "tool").contains("app"));
}

/// The upload of that one-off carries the resolved rules of the owner, not the template.
#[tokio::test]
async fn a_one_off_that_mounts_a_config_uploads_the_resolved_rules_of_its_owner() {
	let mut file = file(TOOL_MOUNTS_TCP);
	let scope = super::resolution_scope(&file, "tool");
	crate::compose::resolve_egress_targets_scoped_with(
		&mut file,
		&scope,
		std::time::Duration::from_secs(1),
		resolves_to("93.184.216.34"),
	)
	.await
	.expect("the lookup answers");
	let upload = super::without_generated_configs(&file, "tool");
	let text = upload.configs["egress-app"].content.clone().unwrap();
	assert!(
		text.contains("fixed 443 api.example.com 443 93.184.216.34"),
		"{text}"
	);
}
#[cfg(test)]
#[path = "egress_more_tests.rs"]
mod more_tests;
