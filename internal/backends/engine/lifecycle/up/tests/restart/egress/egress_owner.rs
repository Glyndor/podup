//! `up` with generated egress proxies: the `--no-recreate` refusal and the
//! kept-container case, the restart the cascade gives an owner of a replaced
//! proxy, and the scope of the lookups of a targeted run.

#[cfg(unix)]
use super::super::super::up_orchestration::engine_with;
#[cfg(unix)]
use crate::engine::fake_podman;
#[cfg(unix)]
use crate::error::ComposeError;

/// A file with the generated proxies in it, as `up` loads it.
#[cfg(unix)]
pub(super) fn loaded_declaration(yaml: &str) -> crate::compose::types::ComposeFile {
	let mut file = crate::parse_str(yaml).unwrap();
	crate::compose::normalize_default_network(&mut file);
	crate::compose::egress::add_proxies(&mut file).unwrap();
	file
}

/// Whether a request is a restart of `name`: the path without its `?timeout=` query.
#[cfg(unix)]
fn posted_restart(request: &str, name: &str) -> bool {
	request.starts_with("POST")
		&& request
			.split('?')
			.next()
			.is_some_and(|path| path.ends_with(&format!("/containers/{name}/restart")))
}

/// A daemon that lists one existing container with a configuration hash that
/// no longer matches the declaration, and refuses everything else.
#[cfg(unix)]
fn stale_container_daemon(name: &'static str) -> fake_podman::FakePodman {
	let started = std::sync::atomic::AtomicBool::new(false);
	fake_podman::start(move |method, target| {
		if let Some(answer) = crate::engine::fake_podman::proxy_answer(method, target, &started) {
			return answer;
		}
		if method == "GET" && target.contains("/containers/json") {
			(
				200,
				format!(
					r#"[{{"Id":"abc","Names":["/{name}"],"Image":"img","ImageID":"sha256:x","Labels":{{"podup.config-hash":"stale","podup.service":"{name}","podup.project":"proj"}}}}]"#
				),
			)
		} else if target.contains("/images/") {
			(200, r#"{"Id":"sha256:x","RepoDigests":[]}"#.to_string())
		} else if method == "GET"
			&& (target.contains("/secrets/")
				|| target.contains("/containers/") && target.contains("/json"))
		{
			(404, r#"{"message":"not found"}"#.to_string())
		} else {
			(200, "{}".to_string())
		}
	})
}

/// Under `--no-recreate`, a container of a declaring service that was created
/// before the declaration is refused: it would keep the routes it was made with.
/// Nothing is created, started or removed.
#[tokio::test]
#[cfg(unix)]
async fn egress_refuses_no_recreate_over_an_old_application_container() {
	let fake = stale_container_daemon("proj-app-1");
	let e = engine_with(fake.client(), "proj");
	let file = loaded_declaration(
		"services:\n  app:\n    image: img\n    networks: [inside]\n    x-podup-egress:\n      - host: example.com\nnetworks:\n  inside:\n    internal: true\n",
	);
	let err = e
		.up_with_options(
			&file,
			false,
			&[],
			&["app".to_string()],
			true,
			false,
			false,
			false,
		)
		.await
		.expect_err("an old container must not be kept under --no-recreate");
	assert!(matches!(err, ComposeError::Unsupported(_)), "{err:?}");
	assert!(
		err.to_string().contains("run up without --no-recreate"),
		"{err}"
	);
	let seen = fake.requests.lock().unwrap();
	// The generated proxy is a dependency and is created before the application is
	// reached; the application itself is never started or removed.
	let creates = seen
		.iter()
		.filter(|r| r.contains("containers/create"))
		.count();
	assert!(creates <= 1, "at most the proxy is created first: {seen:?}");
	assert!(
		!seen
			.iter()
			.any(|r| r.contains("proj-app-1") && r.contains("/start")),
		"the application is not started: {seen:?}"
	);
	assert!(!seen.iter().any(|r| r.starts_with("DELETE")), "{seen:?}");
}

/// The refusal of an old application container removes nothing, so a dependent of
/// that application, running with its current hash, is not restarted either.
#[tokio::test]
#[cfg(unix)]
async fn a_dependent_of_a_refused_application_is_not_restarted() {
	let file = loaded_declaration(
		"services:\n  app:\n    image: img\n    networks: [inside]\n    x-podup-egress:\n      - host: example.com\n  web:\n    image: img\n    depends_on:\n      app:\n        condition: service_started\n        restart: true\nnetworks:\n  inside:\n    internal: true\n",
	);
	let web_hash = hash_for(&file, "web");
	let fake = listing_daemon(vec![
		("proj-app-1".to_string(), "stale".to_string()),
		("proj-web-1".to_string(), web_hash),
	]);
	let e = engine_with(fake.client(), "proj");
	let err = e
		.up_with_options(
			&file,
			false,
			&[],
			&["app".to_string()],
			true,
			false,
			false,
			false,
		)
		.await
		.expect_err("an old application must not be kept under --no-recreate");
	assert!(
		err.to_string().contains("run up without --no-recreate"),
		"{err}"
	);
	let seen = fake.requests.lock().unwrap();
	assert!(!seen.iter().any(|r| r.starts_with("DELETE")), "{seen:?}");
	assert!(
		!seen.iter().any(|r| posted_restart(r, "proj-web-1")),
		"nothing was removed, so the dependent is not restarted: {seen:?}"
	);
}

/// The same refusal for an old generated proxy.
#[tokio::test]
#[cfg(unix)]
async fn egress_refuses_no_recreate_over_an_old_proxy_container() {
	let fake = stale_container_daemon("proj-app-egress-1");
	let e = engine_with(fake.client(), "proj");
	let file = loaded_declaration(
		"services:\n  app:\n    image: img\n    networks: [inside]\n    x-podup-egress:\n      - host: example.com\nnetworks:\n  inside:\n    internal: true\n",
	);
	let err = e
		.up_with_options(
			&file,
			false,
			&[],
			&["app-egress".to_string()],
			true,
			false,
			false,
			false,
		)
		.await
		.expect_err("an old proxy must not be kept under --no-recreate");
	assert!(
		err.to_string().contains("run up without --no-recreate"),
		"{err}"
	);
	let seen = fake.requests.lock().unwrap();
	assert!(
		!seen
			.iter()
			.any(|r| r.contains("containers/create") || r.contains("/start")),
		"{seen:?}"
	);
}

/// A daemon that lists one container of `name` carrying `hash`, and answers
/// every other call as the stale-container daemon does.
#[cfg(unix)]
fn current_container_daemon(name: &'static str, hash: String) -> fake_podman::FakePodman {
	let started = std::sync::atomic::AtomicBool::new(false);
	fake_podman::start(move |method, target| {
		if let Some(answer) = crate::engine::fake_podman::proxy_answer(method, target, &started) {
			return answer;
		}
		if method == "GET" && target.contains("/containers/json") {
			(
				200,
				format!(
					r#"[{{"Id":"abc","Names":["/{name}"],"Image":"img","ImageID":"sha256:x","Labels":{{"podup.config-hash":"{hash}","podup.service":"app","podup.project":"proj"}}}}]"#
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

/// A container whose configuration hash matches the declaration is kept under
/// `--no-recreate`, with no error and no removal.
#[tokio::test]
#[cfg(unix)]
async fn an_existing_egress_container_with_the_current_hash_is_kept_under_no_recreate() {
	let file = loaded_declaration(
		"services:\n  app:\n    image: img\n    networks: [inside]\n    x-podup-egress:\n      - host: example.com\nnetworks:\n  inside:\n    internal: true\n",
	);
	let app = &file.services["app"];
	let probe = engine_with(
		fake_podman::start(|_, _| (404, "{}".to_string())).client(),
		"proj",
	);
	let env = probe.effective_env(app).expect("the environment resolves");
	let hash = crate::engine::container::config_hash(
		app,
		&file,
		"proj",
		&probe.base_dir,
		&std::collections::HashMap::new(),
		&env,
	)
	.expect("the hash computes");
	let fake = current_container_daemon("proj-app-1", hash);
	let e = engine_with(fake.client(), "proj");
	e.up_with_options(
		&file,
		false,
		&[],
		&["app".to_string()],
		true,
		false,
		false,
		false,
	)
	.await
	.expect("a container that carries the current configuration is kept");
	let seen = fake.requests.lock().unwrap();
	assert!(!seen.iter().any(|r| r.starts_with("DELETE")), "{seen:?}");
	assert!(
		!seen.iter().any(|r| posted_restart(r, "proj-app-1")),
		"a kept proxy is not a cause, so its owner is not restarted: {seen:?}"
	);
}

/// A daemon that lists each named container with its hash, and answers the
/// calls `up` makes on the rest the way the other daemons here do.
#[cfg(unix)]
pub(super) fn listing_daemon(containers: Vec<(String, String)>) -> fake_podman::FakePodman {
	let running = containers
		.into_iter()
		.map(|(name, hash)| (name, hash, "running".to_string()))
		.collect();
	listing_daemon_in_states(running)
}

/// Like [`listing_daemon`], with the state of each container given: `(name, hash, state)`.
pub(super) fn listing_daemon_in_states(
	containers: Vec<(String, String, String)>,
) -> fake_podman::FakePodman {
	let started = std::sync::atomic::AtomicBool::new(false);
	fake_podman::start(move |method, target| {
		if let Some(answer) = crate::engine::fake_podman::proxy_answer(method, target, &started) {
			return answer;
		}
		if method == "GET" && target.contains("/containers/json") {
			let entries: Vec<String> = containers
				.iter()
				.map(|(name, hash, state)| {
					format!(
						r#"{{"Id":"{name}","Names":["/{name}"],"Image":"img","ImageID":"sha256:x","State":"{state}","Labels":{{"podup.config-hash":"{hash}","podup.service":"{}","podup.project":"proj"}}}}"#,
						name.trim_start_matches("proj-").trim_end_matches("-1")
					)
				})
				.collect();
			(200, format!("[{}]", entries.join(",")))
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

/// The configuration hash `up` computes for one service of a loaded file, with no uploaded files.
#[cfg(unix)]
pub(super) fn hash_for(file: &crate::compose::types::ComposeFile, service: &str) -> String {
	let probe = engine_with(
		fake_podman::start(|_, _| (404, "{}".to_string())).client(),
		"proj",
	);
	let svc = &file.services[service];
	let env = probe.effective_env(svc).expect("the environment resolves");
	crate::engine::container::config_hash(
		svc,
		file,
		"proj",
		&probe.base_dir,
		&std::collections::HashMap::new(),
		&env,
	)
	.expect("the hash computes")
}

#[cfg(unix)]
const RESTART_FILE: &str = "services:\n  db:\n    image: img\n  web:\n    image: img\n    depends_on:\n      db:\n        condition: service_started\n        restart: true\n";

/// An up-to-date dependent of a dependency that `up` replaced in this run is
/// restarted once, by the cascade, with the grace period in the request.
#[tokio::test]
#[cfg(unix)]
async fn an_up_to_date_dependent_is_restarted_once_after_its_dependency_is_replaced() {
	let file = crate::parse_str(RESTART_FILE).unwrap();
	// `db` exists with a stale hash, so `up` replaces it; `web` is up to date.
	let fake = listing_daemon(vec![
		("proj-db-1".to_string(), "stale".to_string()),
		("proj-web-1".to_string(), hash_for(&file, "web")),
	]);
	let e = engine_with(fake.client(), "proj");
	e.up_with_options(&file, false, &[], &[], false, false, false, false)
		.await
		.expect("the run succeeds");
	let seen = fake.requests.lock().unwrap();
	let restarts: Vec<_> = seen
		.iter()
		.filter(|r| r.contains("proj-web-1/restart"))
		.collect();
	assert_eq!(restarts.len(), 1, "exactly one restart: {seen:?}");
	assert!(
		restarts[0].contains("timeout="),
		"the grace is sent: {seen:?}"
	);
}

/// A dependency that was only created in this run restarts nothing.
#[tokio::test]
#[cfg(unix)]
async fn a_created_dependency_restarts_nothing() {
	let file = crate::parse_str(RESTART_FILE).unwrap();
	let fake = listing_daemon(vec![("proj-web-1".to_string(), hash_for(&file, "web"))]);
	let e = engine_with(fake.client(), "proj");
	e.up_with_options(&file, false, &[], &[], false, false, false, false)
		.await
		.expect("the run succeeds");
	let seen = fake.requests.lock().unwrap();
	assert!(!seen.iter().any(|r| r.contains("/restart")), "{seen:?}");
}

/// A replaced generated proxy restarts its owner once through the cascade.
#[tokio::test]
#[cfg(unix)]
async fn a_replaced_proxy_restarts_its_owner_once() {
	let file = loaded_declaration(
		"services:\n  app:\n    image: img\n    networks: [inside]\n    x-podup-egress:\n      - host: example.com\nnetworks:\n  inside:\n    internal: true\n",
	);
	let fake = listing_daemon(vec![
		("proj-app-1".to_string(), hash_for(&file, "app")),
		("proj-app-egress-1".to_string(), "stale".to_string()),
	]);
	let e = engine_with(fake.client(), "proj");
	e.up_with_options(&file, false, &[], &[], false, false, false, false)
		.await
		.expect("the run succeeds");
	let seen = fake.requests.lock().unwrap();
	let restarts = seen
		.iter()
		.filter(|r| r.contains("proj-app-1/restart"))
		.count();
	assert_eq!(restarts, 1, "the owner is restarted once: {seen:?}");
}

/// A generated proxy that was only created restarts nothing: its owner already
/// runs with the same configuration.
#[tokio::test]
#[cfg(unix)]
async fn a_created_proxy_restarts_nothing() {
	let file = loaded_declaration(
		"services:\n  app:\n    image: img\n    networks: [inside]\n    x-podup-egress:\n      - host: example.com\nnetworks:\n  inside:\n    internal: true\n",
	);
	let fake = listing_daemon(vec![("proj-app-1".to_string(), hash_for(&file, "app"))]);
	let e = engine_with(fake.client(), "proj");
	e.up_with_options(&file, false, &[], &[], false, false, false, false)
		.await
		.expect("the run succeeds");
	let seen = fake.requests.lock().unwrap();
	assert!(!seen.iter().any(|r| r.contains("/restart")), "{seen:?}");
}

/// When the dependency is kept as it was, the up-to-date dependent is not restarted.
#[tokio::test]
#[cfg(unix)]
async fn an_up_to_date_dependent_is_not_restarted_when_nothing_it_depends_on_changed() {
	let file = crate::parse_str(RESTART_FILE).unwrap();
	let fake = listing_daemon(vec![
		("proj-db-1".to_string(), hash_for(&file, "db")),
		("proj-web-1".to_string(), hash_for(&file, "web")),
	]);
	let e = engine_with(fake.client(), "proj");
	e.up_with_options(&file, false, &[], &[], false, false, false, false)
		.await
		.expect("the run succeeds");
	let seen = fake.requests.lock().unwrap();
	assert!(!seen.iter().any(|r| r.contains("/restart")), "{seen:?}");
}

/// `up --no-deps app` does not resolve the `tcp:` name of another service that
/// it does not start, so a name that never resolves does not fail the run.
#[tokio::test]
#[cfg(unix)]
async fn a_targeted_up_does_not_resolve_the_names_of_services_it_does_not_start() {
	let file = loaded_declaration(
		"services:\n  app:\n    image: img\n  other:\n    image: img\n    networks: [inside]\n    x-podup-egress:\n      - tcp: \"never-resolved.invalid:443\"\nnetworks:\n  inside:\n    internal: true\n",
	);
	let fake = listing_daemon(Vec::new());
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
	.expect("the run does not start `other`, so its name is not resolved");
}
