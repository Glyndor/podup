//! A pod that shares the project's name without carrying its `podup.project`
//! label is not reused, and its state is not read as one of the project's.

use super::*;

#[tokio::test]
async fn a_pod_without_the_project_label_is_refused_and_not_removed() {
	let fake = fake_podman::start(|method, target| {
		if method == "GET" && target.contains("/pods/proj/json") {
			(200, r#"{"Name":"proj","Labels":{}}"#.to_string())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let engine = engine_for(&fake, "proj");
	assert!(
		engine.pod_state("desired-hash").await.is_err(),
		"an unlabelled pod must be refused"
	);
	let requests = fake.requests.lock().unwrap().clone();
	assert!(
		!requests.iter().any(|r| r.starts_with("DELETE ")),
		"{requests:?}"
	);
}

/// A pod named after the project that carries `podup.project` but no pod hash
/// label is not one podup made: it is refused, and nothing is removed with it.
#[tokio::test]
async fn a_pod_with_the_project_label_and_no_hash_is_refused_and_not_removed() {
	let fake = fake_podman::start(|method, target| {
		if method == "GET" && target.contains("/pods/proj/json") {
			(
				200,
				r#"{"Name":"proj","Labels":{"podup.project":"proj"}}"#.to_string(),
			)
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let engine = engine_for(&fake, "proj");
	let err = engine
		.pod_state("desired-hash")
		.await
		.expect_err("a pod without the hash label must be refused");
	assert!(err.to_string().contains("proj"), "{err}");
	let requests = fake.requests.lock().unwrap().clone();
	assert!(
		!requests.iter().any(|r| r.starts_with("DELETE ")),
		"{requests:?}"
	);
}

/// An empty hash label is no hash: the pod is refused like one without the label,
/// and nothing is removed with it.
#[tokio::test]
async fn a_pod_with_the_project_label_and_an_empty_hash_is_refused_and_not_removed() {
	let fake = fake_podman::start(|method, target| {
		if method == "GET" && target.contains("/pods/proj/json") {
			(
				200,
				r#"{"Name":"proj","Labels":{"podup.project":"proj","podup.pod-config-hash":""}}"#
					.to_string(),
			)
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let engine = engine_for(&fake, "proj");
	let err = engine
		.pod_state("desired-hash")
		.await
		.expect_err("a pod with an empty hash label must be refused");
	assert!(err.to_string().contains("carries no"), "{err}");
	let requests = fake.requests.lock().unwrap().clone();
	assert!(
		!requests.iter().any(|r| r.starts_with("DELETE ")),
		"{requests:?}"
	);
}
