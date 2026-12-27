use crate::compose::types::ComposeFile;
use crate::engine::fake_podman;
use crate::engine::Engine;

const FILE: &str = "services:\n  web:\n    image: alpine\n";

fn host(listing: &'static str) -> fake_podman::FakePodman {
	fake_podman::start(move |method, target| {
		if method == "GET" && target.contains("/containers/json") {
			(200, listing.to_string())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	})
}

fn container_deletes(fake: &fake_podman::FakePodman) -> Vec<String> {
	fake.requests
		.lock()
		.unwrap()
		.iter()
		.filter(|r| r.starts_with("DELETE ") && r.contains("/containers/"))
		.cloned()
		.collect()
}

/// A container started from an image podup built carries the image's
/// `podup.service` label and no `podup.config-hash`. It is not an orphan of
/// this project, so `--remove-orphans` leaves it running.
#[tokio::test]
#[cfg(unix)]
async fn remove_orphans_leaves_a_container_that_only_inherited_the_service_label() {
	let fake = host(
		r#"[{"Names":["/keepme"],"State":"running","Labels":{"podup.project":"proj","podup.service":"ghost"}}]"#,
	);
	let e = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let file: ComposeFile = crate::parse_str(FILE).unwrap();
	e.remove_orphans(&file)
		.await
		.expect("nothing to remove is not an error");
	assert!(
		container_deletes(&fake).is_empty(),
		"an inherited-only container was removed: {:?}",
		fake.requests.lock().unwrap()
	);
}

/// Control: a container of this project that carries `podup.config-hash` for a
/// service the file does not declare is an orphan and is removed.
#[tokio::test]
#[cfg(unix)]
async fn remove_orphans_removes_an_owned_container_of_an_undeclared_service() {
	let fake = host(
		r#"[{"Names":["/proj-ghost-1"],"State":"running","Labels":{"podup.project":"proj","podup.service":"ghost","podup.config-hash":"h"}}]"#,
	);
	let e = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let file: ComposeFile = crate::parse_str(FILE).unwrap();
	e.remove_orphans(&file).await.unwrap();
	assert!(
		container_deletes(&fake)
			.iter()
			.any(|r| r.contains("/proj-ghost-1")),
		"the owned orphan was not removed: {:?}",
		fake.requests.lock().unwrap()
	);
}
