//! `up` of a declaring service: `--no-deps` needs its proxy running with the
//! current configuration, the proxy's hash follows its rules, and a name that
//! does not resolve creates nothing.

use std::time::Duration;

use super::super::super::up_orchestration::engine_with;
use super::egress_owner::{hash_for, listing_daemon, listing_daemon_in_states, loaded_declaration};
use crate::engine::fake_podman;

const DECLARING: &str = "services:\n  app:\n    image: img\n    networks: [inside]\n    x-podup-egress:\n      - host: example.com\nnetworks:\n  inside:\n    internal: true\n";

const DECLARING_ORG: &str = "services:\n  app:\n    image: img\n    networks: [inside]\n    x-podup-egress:\n      - host: example.org\nnetworks:\n  inside:\n    internal: true\n";

fn answer(
	address: &str,
) -> impl Fn(String, u16) -> std::future::Ready<std::io::Result<Vec<std::net::IpAddr>>> {
	let ip: std::net::IpAddr = address.parse().unwrap();
	move |_host: String, _port: u16| std::future::ready(Ok(vec![ip]))
}

#[tokio::test]
async fn no_deps_refuses_a_declaring_service_whose_proxy_is_not_running() {
	let file = loaded_declaration(DECLARING);
	let fake = listing_daemon(Vec::new());
	let e = engine_with(fake.client(), "proj");
	let err = e
		.up_with_options(
			&file,
			false,
			&[],
			&["app".to_string()],
			false,
			false,
			true,
			false,
		)
		.await
		.expect_err("the proxy is not running")
		.to_string();
	assert!(err.contains("'app'") && err.contains("--no-deps"), "{err}");
	let seen = fake.requests.lock().unwrap();
	assert!(
		!seen.iter().any(|r| r.contains("containers/create")),
		"{seen:?}"
	);
}

#[tokio::test]
async fn no_deps_proceeds_when_the_proxy_runs_with_the_current_configuration() {
	let file = loaded_declaration(DECLARING);
	let fake = listing_daemon(vec![(
		"proj-app-egress-1".to_string(),
		hash_for(&file, "app-egress"),
	)]);
	let e = engine_with(fake.client(), "proj");
	e.up_with_options(
		&file,
		false,
		&[],
		&["app".to_string()],
		false,
		false,
		true,
		false,
	)
	.await
	.expect("a running, up-to-date proxy lets the service start");
}

#[tokio::test]
async fn no_deps_refuses_a_proxy_that_runs_with_an_old_configuration() {
	let old = loaded_declaration(DECLARING);
	let file = loaded_declaration(DECLARING_ORG);
	let fake = listing_daemon(vec![(
		"proj-app-egress-1".to_string(),
		hash_for(&old, "app-egress"),
	)]);
	let e = engine_with(fake.client(), "proj");
	let err = e
		.up_with_options(
			&file,
			false,
			&[],
			&["app".to_string()],
			false,
			false,
			true,
			false,
		)
		.await
		.expect_err("the running proxy is out of date")
		.to_string();
	assert!(err.contains("--no-deps"), "{err}");
}

#[tokio::test]
async fn no_recreate_refuses_a_proxy_created_from_the_old_host_list() {
	let old = loaded_declaration(DECLARING);
	let file = loaded_declaration(DECLARING_ORG);
	let fake = listing_daemon(vec![
		("proj-app-1".to_string(), hash_for(&file, "app")),
		(
			"proj-app-egress-1".to_string(),
			hash_for(&old, "app-egress"),
		),
	]);
	let e = engine_with(fake.client(), "proj");
	let err = e
		.up_with_options(&file, false, &[], &[], true, false, false, false)
		.await
		.expect_err("the kept proxy carries the old list")
		.to_string();
	assert!(err.contains("x-podup-egress"), "{err}");
}

#[tokio::test]
async fn the_proxy_hash_changes_with_its_host_list() {
	let a = loaded_declaration(DECLARING);
	let b = loaded_declaration(DECLARING_ORG);
	assert_ne!(hash_for(&a, "app-egress"), hash_for(&b, "app-egress"));
}

#[tokio::test]
async fn the_proxy_hash_changes_with_a_resolved_address() {
	let mut a = loaded_declaration(
		"services:\n  app:\n    image: img\n    networks: [inside]\n    x-podup-egress:\n      - tcp: \"api.example.com:443\"\nnetworks:\n  inside:\n    internal: true\n",
	);
	let mut b = a.clone();
	let scope: std::collections::HashSet<String> = ["app".to_string()].into_iter().collect();
	crate::compose::resolve_egress_targets_scoped_with(
		&mut a,
		&scope,
		Duration::from_secs(1),
		answer("203.0.113.7"),
	)
	.await
	.expect("the lookup answers");
	crate::compose::resolve_egress_targets_scoped_with(
		&mut b,
		&scope,
		Duration::from_secs(1),
		answer("203.0.113.8"),
	)
	.await
	.expect("the lookup answers");
	assert_ne!(hash_for(&a, "app-egress"), hash_for(&b, "app-egress"));
}

#[tokio::test]
async fn an_up_whose_name_does_not_resolve_creates_nothing() {
	let file = loaded_declaration(
		"services:\n  app:\n    image: img\n    networks: [inside]\n    x-podup-egress:\n      - tcp: \"never-resolved.invalid:443\"\nnetworks:\n  inside:\n    internal: true\n",
	);
	let fake = listing_daemon(Vec::new());
	let e = engine_with(fake.client(), "proj");
	let err = e
		.up_with_options(&file, false, &[], &[], false, false, false, false)
		.await
		.expect_err("the name does not resolve")
		.to_string();
	assert!(err.contains("never-resolved.invalid"), "{err}");
	let seen = fake.requests.lock().unwrap();
	assert!(
		!seen.iter().any(|r| r.contains("containers/create")),
		"{seen:?}"
	);
}

#[tokio::test]
async fn force_recreate_replaces_a_stale_declaring_container() {
	let file = loaded_declaration(DECLARING);
	let fake = listing_daemon(vec![
		("proj-app-1".to_string(), "stale".to_string()),
		(
			"proj-app-egress-1".to_string(),
			hash_for(&file, "app-egress"),
		),
	]);
	let e = engine_with(fake.client(), "proj");
	e.up_with_options(&file, false, &[], &[], false, true, false, false)
		.await
		.expect("force-recreate replaces the stale container");
	let seen = fake.requests.lock().unwrap();
	assert!(
		seen.iter().any(|r| r.contains("containers/create")),
		"{seen:?}"
	);
}

/// A container without `podup.config-hash` is not one podup created, so `up
/// --no-recreate` does not keep it as the replica. The replica's create goes to
/// Podman, which refuses the name that container holds, and the error names it.
/// Nothing of that container is stopped or removed.
#[tokio::test]
async fn no_recreate_reports_the_name_of_a_container_without_a_config_hash_label() {
	let file = loaded_declaration(DECLARING);
	let fake = fake_podman::start(|method, target| {
		if method == "GET" && target.contains("/containers/json") {
			(
				200,
				r#"[{"Id":"abc","Names":["/proj-app-1"],"Image":"img","ImageID":"sha256:x","State":"running","Labels":{"podup.service":"app","podup.project":"proj"}}]"#.to_string(),
			)
		} else if method == "POST" && target.contains("/containers/create") {
			(
				409,
				r#"{"message":"the container name \"proj-app-1\" is already in use"}"#.to_string(),
			)
		} else if method == "GET"
			&& (target.contains("/secrets/")
				|| target.contains("/containers/") && target.contains("/json"))
		{
			(404, r#"{"message":"not found"}"#.to_string())
		} else if target.contains("/images/") {
			(200, r#"{"Id":"sha256:x","RepoDigests":[]}"#.to_string())
		} else {
			(200, "{}".to_string())
		}
	});
	let e = engine_with(fake.client(), "proj");
	let result = e
		.up_with_options(&file, false, &[], &[], true, false, false, false)
		.await;
	let message = match &result {
		Err(err) => err.to_string(),
		Ok(()) => String::new(),
	};
	assert!(
		message.contains("proj-app-1"),
		"the error does not name the container that holds the replica's name: {result:?}"
	);
	let seen = fake.requests.lock().unwrap();
	assert!(
		seen.iter().any(|r| r.contains("containers/create")),
		"the replica was not sent to Podman: {seen:?}"
	);
	assert!(
		!seen
			.iter()
			.any(|r| r.contains("proj-app-1") && (r.starts_with("DELETE ") || r.contains("/stop"))),
		"the container without a config hash was stopped or removed: {seen:?}"
	);
}

#[tokio::test]
async fn no_deps_naming_the_proxy_too_starts_it_in_the_same_run() {
	let file = loaded_declaration(DECLARING);
	let fake = listing_daemon(Vec::new());
	let e = engine_with(fake.client(), "proj");
	e.up_with_options(
		&file,
		false,
		&[],
		&["app".to_string(), "app-egress".to_string()],
		false,
		false,
		true,
		false,
	)
	.await
	.expect("the proxy is one of the services this run starts");
	let seen = fake.requests.lock().unwrap();
	assert!(
		seen.iter().any(|r| r.contains("proj-app-egress-1/start")),
		"{seen:?}"
	);
}

#[tokio::test]
async fn no_deps_refuses_a_declaring_service_whose_proxy_is_missing_from_the_file() {
	let mut file = loaded_declaration(DECLARING);
	file.services.shift_remove("app-egress");
	let fake = listing_daemon(Vec::new());
	let e = engine_with(fake.client(), "proj");
	let err = e
		.up_with_options(
			&file,
			false,
			&[],
			&["app".to_string()],
			false,
			false,
			true,
			false,
		)
		.await
		.expect_err("no proxy is running or in the file")
		.to_string();
	assert!(err.contains("'app'") && err.contains("--no-deps"), "{err}");
}

#[tokio::test]
async fn no_deps_refuses_a_stopped_proxy_even_with_the_current_configuration() {
	let file = loaded_declaration(DECLARING);
	let fake = listing_daemon_in_states(vec![(
		"proj-app-egress-1".to_string(),
		hash_for(&file, "app-egress"),
		"exited".to_string(),
	)]);
	let e = engine_with(fake.client(), "proj");
	let err = e
		.up_with_options(
			&file,
			false,
			&[],
			&["app".to_string()],
			false,
			false,
			true,
			false,
		)
		.await
		.expect_err("a stopped proxy is not a proxy")
		.to_string();
	assert!(err.contains("--no-deps"), "{err}");
	let seen = fake.requests.lock().unwrap();
	assert!(
		!seen
			.iter()
			.any(|r| r.contains("containers/create") || r.contains("/start")),
		"{seen:?}"
	);
}

const TWO_OWNERS: &str = "services:\n  app:\n    image: img\n    networks: [inside]\n    x-podup-egress:\n      - host: example.com\n  web:\n    image: img\n    networks: [inside]\n    x-podup-egress:\n      - host: example.org\nnetworks:\n  inside:\n    internal: true\n";

#[tokio::test]
async fn no_deps_names_the_first_owner_when_no_proxy_runs() {
	let file = loaded_declaration(TWO_OWNERS);
	let fake = listing_daemon(Vec::new());
	let e = engine_with(fake.client(), "proj");
	let err = e
		.up_with_options(
			&file,
			false,
			&[],
			&["app".to_string(), "web".to_string()],
			false,
			false,
			true,
			false,
		)
		.await
		.expect_err("no proxy runs")
		.to_string();
	assert!(err.contains("'app'") && !err.contains("'web'"), "{err}");
}

#[tokio::test]
async fn no_deps_names_the_owner_whose_proxy_does_not_run() {
	let file = loaded_declaration(TWO_OWNERS);
	let fake = listing_daemon(vec![(
		"proj-app-egress-1".to_string(),
		hash_for(&file, "app-egress"),
	)]);
	let e = engine_with(fake.client(), "proj");
	let err = e
		.up_with_options(
			&file,
			false,
			&[],
			&["app".to_string(), "web".to_string()],
			false,
			false,
			true,
			false,
		)
		.await
		.expect_err("the second proxy does not run")
		.to_string();
	assert!(err.contains("'web'") && !err.contains("'app'"), "{err}");
}

#[tokio::test]
async fn no_deps_refuses_a_container_carrying_the_proxy_hash_under_another_service() {
	let file = loaded_declaration(DECLARING);
	let fake = listing_daemon(vec![(
		"proj-app-1".to_string(),
		hash_for(&file, "app-egress"),
	)]);
	let e = engine_with(fake.client(), "proj");
	let err = e
		.up_with_options(
			&file,
			false,
			&[],
			&["app".to_string()],
			false,
			false,
			true,
			false,
		)
		.await
		.expect_err("that container is not the proxy")
		.to_string();
	assert!(err.contains("--no-deps"), "{err}");
}

#[tokio::test]
async fn no_deps_of_a_service_without_a_declaration_is_not_affected_by_another_names_failure() {
	let file = loaded_declaration(
		"services:\n  app:\n    image: img\n    networks: [inside]\n    x-podup-egress:\n      - tcp: \"never-resolved.invalid:443\"\n  plain:\n    image: img\nnetworks:\n  inside:\n    internal: true\n",
	);
	let fake = listing_daemon(Vec::new());
	let e = engine_with(fake.client(), "proj");
	e.up_with_options(
		&file,
		false,
		&[],
		&["plain".to_string()],
		false,
		false,
		true,
		false,
	)
	.await
	.expect("the declaring service is not started, so its name is not looked up");
}

/// A daemon that lists one container with the given labels and the current hash
/// of the proxy, as `up` reads them.
pub(super) fn labelled_container_daemon(labels: String) -> fake_podman::FakePodman {
	fake_podman::start(move |method, target| {
		if method == "GET" && target.contains("/containers/json") {
			(
				200,
				format!(
					r#"[{{"Id":"abc","Names":["/proj-app-egress-1"],"Image":"img","ImageID":"sha256:x","State":"running","Labels":{labels}}}]"#
				),
			)
		} else if method == "GET"
			&& (target.contains("/secrets/")
				|| target.contains("/containers/") && target.contains("/json"))
		{
			(404, r#"{"message":"not found"}"#.to_string())
		} else if target.contains("/images/") {
			(200, r#"{"Id":"sha256:x","RepoDigests":[]}"#.to_string())
		} else {
			(200, "{}".to_string())
		}
	})
}

#[tokio::test]
async fn no_deps_refuses_a_running_proxy_without_a_config_hash_label() {
	let file = loaded_declaration(DECLARING);
	let fake = labelled_container_daemon(
		r#"{"podup.service":"app-egress","podup.project":"proj"}"#.to_string(),
	);
	let e = engine_with(fake.client(), "proj");
	let err = e
		.up_with_options(
			&file,
			false,
			&[],
			&["app".to_string()],
			false,
			false,
			true,
			false,
		)
		.await
		.expect_err("a container with no hash is not the current proxy")
		.to_string();
	assert!(err.contains("--no-deps"), "{err}");
	let seen = fake.requests.lock().unwrap();
	assert!(
		!seen.iter().any(|r| r.contains("containers/create")),
		"{seen:?}"
	);
}

#[tokio::test]
async fn no_deps_refuses_another_projects_container_as_the_proxy() {
	let file = loaded_declaration(DECLARING);
	let hash = hash_for(&file, "app-egress");
	let fake = labelled_container_daemon(format!(
		r#"{{"podup.service":"app-egress","podup.project":"other","podup.config-hash":"{hash}"}}"#
	));
	let e = engine_with(fake.client(), "proj");
	let err = e
		.up_with_options(
			&file,
			false,
			&[],
			&["app".to_string()],
			false,
			false,
			true,
			false,
		)
		.await
		.expect_err("another project's container is not this project's proxy")
		.to_string();
	assert!(err.contains("--no-deps"), "{err}");
}
