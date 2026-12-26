use super::filter_orphans;
use std::collections::HashSet;

#[cfg(unix)]
use crate::compose::types::{ComposeFile, Service};
#[cfg(unix)]
use crate::engine::fake_podman;
#[cfg(unix)]
use crate::engine::Engine;
#[cfg(unix)]
use crate::error::ComposeError;

#[cfg(unix)]
fn engine_with(client: crate::libpod::Client, project: &str) -> Engine {
	Engine::with_base_dir(client, project.into(), std::env::temp_dir())
}

/// #598: `--remove-orphans` that can't remove every orphan (e.g. an active
/// exec session) must not exit 0 with one silently left behind, but a
/// sibling orphan that removes cleanly must still be reclaimed.
#[cfg(unix)]
#[tokio::test]
async fn remove_orphans_propagates_a_real_failure_after_completing_the_rest() {
	// "web" is still declared in the file (known); the two "ghost" containers
	// are not, so both are orphans.
	let containers = r#"[
		{"Names":["/proj-web-1"],"Labels":{"podup.config-hash":"h"}},
		{"Names":["/proj-ghost-1"],"Labels":{"podup.config-hash":"h"}},
		{"Names":["/proj-ghost-2"],"Labels":{"podup.config-hash":"h"}}
	]"#;
	let fake = fake_podman::start(move |method, target| {
		if method == "GET" && target.contains("/containers/json") {
			(200, containers.to_string())
		} else if method == "DELETE" && target.contains("/proj-ghost-1?force=true") {
			(200, String::new())
		} else if method == "DELETE" && target.contains("/proj-ghost-2?force=true") {
			(500, r#"{"message":"device or resource busy"}"#.to_string())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let e = engine_with(fake.client(), "proj");

	let mut file = ComposeFile::default();
	file.services.insert("web".into(), Service::default());

	let err = e
		.remove_orphans(&file)
		.await
		.expect_err("a real orphan-removal failure must propagate");
	assert!(
		matches!(err, ComposeError::Podman(ref pe) if pe.is_status(500)),
		"got {err:?}"
	);

	let seen = fake.requests.lock().unwrap();
	assert!(
		seen.iter()
			.any(|r| r.contains("DELETE") && r.contains("/proj-ghost-1?force=true")),
		"expected proj-ghost-1 to still be removed despite proj-ghost-2 failing: {seen:?}"
	);
}

/// An orphan that is already gone (404) stays an idempotent no-op.
#[cfg(unix)]
#[tokio::test]
async fn remove_orphans_tolerates_already_gone() {
	let containers = r#"[{"Names":["/proj-ghost-1"],"Labels":{"podup.config-hash":"h"}}]"#;
	let fake = fake_podman::start(move |method, target| {
		if method == "GET" && target.contains("/containers/json") {
			(200, containers.to_string())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let e = engine_with(fake.client(), "proj");
	let file = ComposeFile::default();

	e.remove_orphans(&file)
		.await
		.expect("an already-gone orphan must still exit 0");
}

#[test]
fn filter_orphans_keeps_only_unknown_names() {
	let known: HashSet<String> = ["web-1".to_string(), "db".to_string()].into();
	let names = vec![
		"web-1".to_string(),
		"db".to_string(),
		"old-cache".to_string(),
	];
	assert_eq!(filter_orphans(names, &known), vec!["old-cache".to_string()]);
}

#[test]
fn filter_orphans_empty_when_all_known() {
	let known: HashSet<String> = ["web".to_string()].into();
	assert!(filter_orphans(vec!["web".to_string()], &known).is_empty());
}

/// Infra containers are not project services and must survive orphan listing.
#[cfg(unix)]
#[tokio::test]
async fn infra_containers_are_never_orphans() {
	let containers = r#"[
		{"Names":["/proj-pod-infra"],"IsInfra":true,"Labels":{}},
		{"Names":["/proj-old-infra"],"IsInfra":true,"Labels":{"podup.service":"removed","podup.config-hash":"h"}}
	]"#;
	let fake = fake_podman::start(move |method, target| {
		if method == "GET" && target.contains("/containers/json") {
			(200, containers.to_string())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let e = engine_with(fake.client(), "proj");
	let mut file = ComposeFile::default();
	file.services.insert("web".into(), Service::default());

	let orphans = e.orphan_container_names(&file).await.unwrap().owned;
	assert!(orphans.is_empty(), "got {orphans:?}");
}

/// A failed container listing must leave every container untouched.
#[cfg(unix)]
#[tokio::test]
async fn remove_orphans_does_not_delete_when_listing_fails() {
	let fake = fake_podman::start(|method, target| {
		if method == "GET" && target.contains("/containers/json") {
			(500, r#"{"message":"listing failed"}"#.to_string())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let e = engine_with(fake.client(), "proj");
	let file = ComposeFile::default();

	assert!(e.remove_orphans(&file).await.is_err());
	let seen = fake.requests.lock().unwrap();
	assert!(
		!seen.iter().any(|r| r.contains("DELETE")),
		"no container should be deleted after a failed listing: {seen:?}"
	);
}

/// A container the project started for a job is not an orphan: the job is
/// declared in the file, only under `jobs:` instead of `services:`.
#[cfg(unix)]
#[tokio::test]
async fn a_job_container_is_not_an_orphan() {
	let containers = r#"[
		{"Names":["/proj-web-1"],"Labels":{"podup.config-hash":"h"}},
		{"Names":["/proj-nightly-1"],"Labels":{"podup.config-hash":"h"}},
		{"Names":["/proj-ghost-1"],"Labels":{"podup.config-hash":"h"}}
	]"#;
	let fake = fake_podman::start(move |method, target| {
		if method == "GET" && target.contains("/containers/json") {
			(200, containers.to_string())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let e = engine_with(fake.client(), "proj");
	let file = crate::parse_str(
		"services:\n  web:\n    image: x\njobs:\n  nightly:\n    image: x\n    triggers: {manual: true}\n",
	)
	.unwrap();

	let orphans = e.orphan_container_names(&file).await.unwrap().owned;
	assert_eq!(
		orphans,
		["proj-ghost-1"],
		"only the undeclared one is an orphan"
	);
}

/// The containers the project has: a service, two one-off runs of a job (one
/// with the name `run` gives it and no label, as older versions made it; one
/// with the label and a name of the user's choice), the one-off run of a job the
/// file no longer declares, a replica beyond the declared count, and a
/// container with a run-like name but no identity labels. Only the job that is
/// gone and the unlabelled container are orphans.
#[cfg(unix)]
#[tokio::test]
async fn the_one_off_runs_of_a_declared_job_are_not_orphans() {
	let containers = r#"[
		{"Names":["/proj-web-1"],"Labels":{"podup.service":"web","podup.config-hash":"h"}},
		{"Names":["/proj-nightly-run-1234"],"Labels":{"podup.service":"nightly","podup.config-hash":"h"}},
		{"Names":["/my-own-name"],"Labels":{"podup.service":"nightly","podup.config-hash":"h","podup.oneoff":"true"}},
		{"Names":["/proj-removed-run-77"],"Labels":{"podup.service":"removed","podup.config-hash":"h","podup.oneoff":"true"}},
		{"Names":["/proj-web-3"],"Labels":{"podup.service":"web","podup.config-hash":"h"}},
		{"Names":["/proj-nightly-run-5"],"Labels":{"podup.config-hash":"h"}}
	]"#;
	let fake = fake_podman::start(move |method, target| {
		if method == "GET" && target.contains("/containers/json") {
			(200, containers.to_string())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let e = engine_with(fake.client(), "proj");
	let file = crate::parse_str(
		"services:\n  web:\n    image: x\njobs:\n  nightly:\n    image: x\n    triggers: {manual: true}\n",
	)
	.unwrap();

	let mut orphans = e.orphan_container_names(&file).await.unwrap().owned;
	orphans.sort();
	assert_eq!(
		orphans,
		["proj-nightly-run-5", "proj-removed-run-77"],
		"whatever is labelled with something declared is its own"
	);
}

/// Replicas made by `--scale`, and a container left under an earlier
/// `container_name`, belong to a declared service and must survive.
#[cfg(unix)]
#[tokio::test]
async fn containers_labelled_with_a_declared_service_are_kept() {
	let containers = r#"[
		{"Names":["/proj-web-1"],"Labels":{"podup.service":"web","podup.config-hash":"h"}},
		{"Names":["/proj-web-2"],"Labels":{"podup.service":"web","podup.config-hash":"h"}},
		{"Names":["/proj-web-3"],"Labels":{"podup.service":"web","podup.config-hash":"h"}},
		{"Names":["/fixed"],"Labels":{"podup.service":"db","podup.config-hash":"h"}},
		{"Names":["/old-fixed"],"Labels":{"podup.service":"db","podup.config-hash":"h"}}
	]"#;
	let fake = fake_podman::start(move |method, target| {
		if method == "GET" && target.contains("/containers/json") {
			(200, containers.to_string())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let e = engine_with(fake.client(), "proj");
	let file = crate::parse_str(
		"services:\n  web:\n    image: x\n  db:\n    image: x\n    container_name: fixed\n",
	)
	.unwrap();

	let orphans = e.orphan_container_names(&file).await.unwrap().owned;
	assert!(orphans.is_empty(), "got {orphans:?}");
}

/// A container of a service the file no longer declares is removed, even when
/// its name is one the file still uses.
#[cfg(unix)]
#[tokio::test]
async fn remove_orphans_removes_only_undeclared_services() {
	let containers = r#"[
		{"Names":["/proj-web-5"],"Labels":{"podup.service":"web","podup.config-hash":"h"}},
		{"Names":["/fixed"],"Labels":{"podup.service":"gone","podup.config-hash":"h"}}
	]"#;
	let fake = fake_podman::start(move |method, target| {
		if method == "GET" && target.contains("/containers/json") {
			(200, containers.to_string())
		} else {
			(200, String::new())
		}
	});
	let e = engine_with(fake.client(), "proj");
	let file =
		crate::parse_str("services:\n  web:\n    image: x\n    container_name: fixed\n").unwrap();

	e.remove_orphans(&file).await.unwrap();

	let seen = fake.requests.lock().unwrap();
	let removed: Vec<_> = seen.iter().filter(|r| r.contains("DELETE")).collect();
	assert_eq!(removed.len(), 1, "got {removed:?}");
	assert!(removed[0].contains("/containers/fixed?force=true"));
}
