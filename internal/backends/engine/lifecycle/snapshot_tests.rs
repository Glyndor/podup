//! The bulk project snapshot `up` builds from one container-list response.
//!
//! Two facts about it are pinned here: it carries the `podup.oneoff` label
//! through, and the scale reconciliation leaves a one-off container alone.

use crate::engine::lifecycle::ExistingContainer;
use crate::libpod::types::container::ContainerListEntry;

/// The snapshot must record which containers are one-off `run` containers.
///
/// The label is the only marker that says so: the name carries the run's PID
/// instead of a replica index, and the service label is the same one the
/// replicas carry.
#[test]
fn snapshot_records_the_oneoff_label() {
	let entries: Vec<ContainerListEntry> = serde_json::from_str(
		r#"[
			{"Names":["/proj-web-1"],"Labels":{"podup.service":"web","podup.config-hash":"h"}},
			{"Names":["/proj-web-run-4242"],"Labels":{"podup.service":"web","podup.oneoff":"true","podup.config-hash":"h"}}
		]"#,
	)
	.expect("the container list must deserialize");

	let existing = ExistingContainer::snapshot(&entries);

	let replica = existing
		.get("proj-web-1")
		.expect("the replica is in the snapshot");
	assert!(!replica.oneoff, "a replica is not a one-off container");
	let oneoff = existing
		.get("proj-web-run-4242")
		.expect("the one-off container is in the snapshot");
	assert!(
		oneoff.oneoff,
		"the `podup.oneoff=true` label must reach the snapshot"
	);
}

/// A container started by hand from an image podup built carries the image's
/// `podup.project` and `podup.service` labels and no `podup.config-hash`. The
/// snapshot leaves it out, so `up` neither reuses nor replaces it, while the
/// replica podup created is still in the snapshot.
#[test]
fn snapshot_leaves_out_a_container_that_only_inherited_the_labels() {
	let entries: Vec<ContainerListEntry> = serde_json::from_str(
		r#"[
			{"Id":"abc","Names":["/keepme"],"Image":"app-web:latest","ImageID":"sha256:x","State":"running","Labels":{"podup.project":"proj","podup.service":"web"}},
			{"Id":"def","Names":["/proj-web-1"],"Image":"app-web:latest","ImageID":"sha256:x","State":"running","Labels":{"podup.project":"proj","podup.service":"web","podup.config-hash":"h"}}
		]"#,
	)
	.expect("the container list must deserialize");

	let existing = ExistingContainer::snapshot(&entries);

	assert!(
		!existing.contains_key("keepme"),
		"a container that only inherited the labels entered the snapshot: {:?}",
		existing.keys().collect::<Vec<_>>()
	);
	assert!(
		existing.contains_key("proj-web-1"),
		"the replica podup created is missing from the snapshot"
	);
}

/// A container created by `run` is not a replica of the service it names, so
/// reconciling the replica count must leave it running.
///
/// `run -d web` creates `proj-web-run-<pid>` with the same `podup.service`
/// label as the replicas. Scaling the service reads every container carrying
/// that label as a replica candidate, and the one-off's name is not in the
/// desired set, so it used to be stopped and deleted — losing the writable
/// layer of a task that was still running.
#[cfg(unix)]
#[tokio::test]
async fn scale_leaves_a_one_off_container_running() {
	use crate::engine::fake_podman;
	use crate::engine::Engine;

	// The container list the `up` walk reads: one replica of `web` and one
	// one-off container of the same service.
	let live = r#"[
		{"Names":["/proj-web-1"],"State":"running","Labels":{"podup.service":"web","podup.config-hash":"h"}},
		{"Names":["/proj-web-run-4242"],"State":"running","Labels":{"podup.service":"web","podup.oneoff":"true"}}
	]"#;
	let fake = fake_podman::start(move |method, target| {
		if method == "GET" && target.contains("/containers/json") {
			(200, live.to_string())
		} else {
			(200, String::new())
		}
	});
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());

	let entries: Vec<ContainerListEntry> =
		serde_json::from_str(live).expect("the list deserializes");
	let existing = ExistingContainer::snapshot(&entries);

	// Scale `web` down to zero: every replica is surplus, and the one-off
	// container must not be treated as one.
	engine
		.remove_surplus_replicas(
			"web",
			&crate::compose::types::Service::default(),
			0,
			&existing,
		)
		.await
		.expect("the reconciliation must succeed");

	let seen = fake.requests.lock().unwrap();
	assert!(
		!seen.iter().any(|r| r.contains("proj-web-run-4242")),
		"a one-off container must not be stopped or removed by the scale reconciliation: {seen:?}"
	);
	assert!(
		seen.iter().any(|r| r.contains("proj-web-1")),
		"the surplus replica must still be reclaimed: {seen:?}"
	);
}

/// The directory a container was created from is carried into the snapshot, so
/// `up` can tell whether a relative bind of it resolves to the same host path.
#[test]
fn snapshot_records_the_working_dir_label() {
	let entries: Vec<ContainerListEntry> = serde_json::from_str(
		r#"[
			{"Names":["/proj-web-1"],"Labels":{"podup.service":"web","podup.working_dir":"/srv/a","podup.config-hash":"h"}},
			{"Names":["/proj-api-1"],"Labels":{"podup.service":"api","podup.config-hash":"h"}}
		]"#,
	)
	.expect("the container list must deserialize");

	let existing = ExistingContainer::snapshot(&entries);

	assert_eq!(
		existing["proj-web-1"].working_dir.as_deref(),
		Some("/srv/a"),
		"the working dir label must reach the snapshot"
	);
	assert_eq!(existing["proj-api-1"].working_dir, None);
}

/// The pod a container is a member of is read from its `PodName`, which the pod
/// gate compares against the project before it removes or keeps anything.
#[test]
fn snapshot_takes_the_pod_from_the_pod_name_field() {
	let entries: Vec<ContainerListEntry> = serde_json::from_str(
		r#"[
			{"Names":["/proj-web-1"],"PodName":"proj","Labels":{"podup.service":"web","podup.config-hash":"h"}}
		]"#,
	)
	.expect("the container list must deserialize");

	let existing = ExistingContainer::snapshot(&entries);

	assert_eq!(existing["proj-web-1"].pod_name, "proj");
}
