//! A pod that holds a container of another project, or of none, is never
//! removed: `up` refuses to replace it, `down` leaves it in place and says so.

use super::*;

const OTHERS_CONTAINER: &str = r#"{"Id":"other1","Names":["/proj-other-1"],"State":"running","Labels":{"podup.project":"other"},"PodName":"proj"}"#;

/// A daemon whose project pod is owned by `proj` and holds `proj-other-1`. The
/// listing of the pod's members is the only container listing answered with it.
fn fake_with_foreign_member(stale: bool) -> fake_podman::FakePodman {
	let hash = if stale { "other" } else { "current" };
	let pod = format!(
		r#"{{"Name":"proj","Labels":{{"podup.project":"proj","podup.pod-config-hash":"{hash}"}},"NumContainers":1}}"#
	);
	fake_podman::start(move |method, target| {
		if method == "GET" && target.contains("/pods/proj/json") {
			(200, pod.clone())
		} else if method == "GET" && target.contains("/pods/json") {
			(
				200,
				r#"[{"Name":"proj","Labels":{"podup.project":"proj"}}]"#.to_string(),
			)
		} else if method == "GET" && target.contains("pod%22") {
			(200, format!("[{OTHERS_CONTAINER}]"))
		} else if method == "GET" && target.contains("/containers/json") {
			(200, "[]".to_string())
		} else if method == "DELETE" {
			(200, String::new())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	})
}

fn deletes_the_pod(fake: &fake_podman::FakePodman) -> bool {
	fake.requests
		.lock()
		.unwrap()
		.iter()
		.any(|r| r.starts_with("DELETE ") && r.contains("/pods/proj"))
}

#[tokio::test]
async fn a_stale_pod_holding_another_projects_container_is_refused_and_kept() {
	let fake = fake_with_foreign_member(true);
	let engine = engine_for(&fake, "proj");
	let err = engine
		.ensure_pod(
			&parse_str("x-podman-pod: true\nservices:\n  web:\n    image: nginx\n").unwrap(),
			&[],
		)
		.await
		.expect_err("a pod holding a container of another project must be refused");
	assert!(err.to_string().contains("proj-other-1"), "{err}");
	assert!(!deletes_the_pod(&fake));
}

#[tokio::test]
async fn down_keeps_the_pod_that_holds_another_projects_container() {
	let fake = fake_with_foreign_member(false);
	let engine = engine_for(&fake, "proj");
	engine
		.remove_pod()
		.await
		.expect("the pod is left in place, which is not an error");
	assert!(!deletes_the_pod(&fake));
}

#[tokio::test]
async fn the_orphan_sweep_keeps_the_pod_that_holds_another_projects_container() {
	let fake = fake_with_foreign_member(false);
	let engine = engine_for(&fake, "proj");
	assert!(engine.remove_project_pods_by_label().await.is_none());
	assert!(!deletes_the_pod(&fake));
}

#[tokio::test]
async fn a_pod_member_the_listing_names_by_nothing_is_refused_whatever_its_label() {
	// The entry has no `Names` but carries this project's label: it is still a
	// member that is not ours, so the pod is not replaced over it.
	let fake = fake_podman::start(|method, target| {
		if method == "GET" && target.contains("pod%22") {
			(
				200,
				r#"[{"Id":"abc123","PodName":"proj","Labels":{"podup.project":"proj"}}]"#
					.to_string(),
			)
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let engine = engine_for(&fake, "proj");
	let err = engine
		.refuse_foreign_members()
		.await
		.expect_err("a pod member with no name is not one of ours and must be refused");
	assert!(
		err.to_string().contains("unnamed container abc123"),
		"{err}"
	);
}
