//! `up --no-deps` cases with a proxy that is not a generated one, that is paused or
//! created, or that comes from an empty declaration.

use super::super::super::up_orchestration::engine_with;
use super::egress_no_deps::labelled_container_daemon;
use super::egress_owner::{hash_for, listing_daemon, listing_daemon_in_states, loaded_declaration};

const DECLARING: &str = "services:\n  app:\n    image: img\n    networks: [inside]\n    x-podup-egress:\n      - host: example.com\nnetworks:\n  inside:\n    internal: true\n";

/// A proxy that is paused or created is not running.
#[tokio::test]
async fn no_deps_refuses_a_proxy_that_is_paused_or_created() {
	for state in ["paused", "created"] {
		let file = loaded_declaration(DECLARING);
		let fake = listing_daemon_in_states(vec![(
			"proj-app-egress-1".to_string(),
			hash_for(&file, "app-egress"),
			state.to_string(),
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
			.expect_err("only a running proxy counts")
			.to_string();
		assert!(err.contains("--no-deps"), "{state}: {err}");
	}
}

/// An empty declaration generates a proxy, which must run before `--no-deps` starts the service.
#[tokio::test]
async fn no_deps_refuses_an_empty_declaration_when_no_proxy_runs() {
	let file = loaded_declaration("services:\n  app:\n    image: img\n    networks: [inside]\n    x-podup-egress: []\nnetworks:\n  inside:\n    internal: true\n");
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
		.expect_err("the empty declaration still has a proxy")
		.to_string();
	assert!(err.contains("--no-deps"), "{err}");
}

/// Only a generated proxy is the proxy: a service the author named `app-egress`, with
/// no mark, is not, even when a running container carries its name and hash.
#[tokio::test]
async fn no_deps_refuses_an_authors_service_named_like_the_proxy() {
	let mut file = loaded_declaration(DECLARING);
	file.services
		.get_mut("app-egress")
		.expect("the proxy is generated")
		.unknown
		.shift_remove(crate::compose::egress::MARK);
	let hash = hash_for(&file, "app-egress");
	let fake = labelled_container_daemon(format!(
		r#"{{"podup.service":"app-egress","podup.project":"proj","podup.config-hash":"{hash}"}}"#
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
		.expect_err("the author's service is not the proxy")
		.to_string();
	assert!(err.contains("--no-deps"), "{err}");
}

/// The owner's own up-to-date container does not stand for its proxy.
#[tokio::test]
async fn no_deps_refuses_when_only_the_owner_is_up_to_date() {
	let file = loaded_declaration(DECLARING);
	let fake = listing_daemon(vec![("proj-app-1".to_string(), hash_for(&file, "app"))]);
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
		.expect_err("the owner's container is not the proxy")
		.to_string();
	assert!(err.contains("--no-deps"), "{err}");
	let seen = fake.requests.lock().unwrap();
	assert!(
		!seen.iter().any(|r| r.contains("containers/create")),
		"{seen:?}"
	);
}

/// A running container is not the proxy when the file carries no generated proxy.
#[tokio::test]
async fn no_deps_refuses_a_container_when_the_file_has_no_generated_proxy() {
	let mut file = loaded_declaration(DECLARING);
	let hash = hash_for(&file, "app-egress");
	file.services.shift_remove("app-egress");
	let fake = labelled_container_daemon(format!(
		r#"{{"podup.service":"app-egress","podup.project":"proj","podup.config-hash":"{hash}"}}"#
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
		.expect_err("the file has no proxy to match")
		.to_string();
	assert!(err.contains("--no-deps"), "{err}");
}

/// A service that declares nothing is not refused under `--no-deps`: no declaring
/// service is started, so the gate has no proxy to check.
#[tokio::test]
async fn no_deps_of_a_plain_service_is_not_refused_without_a_proxy() {
	let file = loaded_declaration(
		"services:\n  app:\n    image: img\n    networks: [inside]\n    x-podup-egress:\n      - host: example.com\n  plain:\n    image: img\nnetworks:\n  inside:\n    internal: true\n",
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
	.expect("no declaring service is started, so no proxy is needed");
}
