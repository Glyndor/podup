//! A failed `up` that leaves anonymous volumes behind returns the error it
//! failed with, unchanged. The notice about the volumes goes out as a warning.

use std::collections::HashMap;

use crate::engine::fake_podman;
use crate::engine::Engine;
use crate::libpod::types::container::ContainerMount;

const FILE: &str = "services:\n  web:\n    image: nginx\n";

/// The error `up` returns, with or without a volume left behind by a pod that
/// was removed. The daemon answers 404 to everything, so the body fails.
async fn failure(left_behind: bool) -> crate::error::ComposeError {
	let fake = fake_podman::start(|_, _| (404, r#"{"message":"not found"}"#.to_string()));
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	if left_behind {
		let mount: ContainerMount = serde_json::from_str(
			r#"{"Type":"volume","Name":"live-vol","Destination":"/data","RW":true}"#,
		)
		.expect("a mount");
		engine.pod_handover.lock().unwrap().insert(
			"proj-web-1".to_string(),
			(
				"web".to_string(),
				HashMap::from([("/data".to_string(), mount)]),
			),
		);
	}
	let file = crate::parse_str(FILE).unwrap();
	engine
		.run_up(&file, &[], &[], false, false, false, true, false)
		.await
		.expect_err("the daemon answers 404 to everything")
}

#[tokio::test]
async fn a_failed_up_returns_its_own_error_when_volumes_are_left_behind() {
	let plain = failure(false).await;
	let with_volumes = failure(true).await;

	assert_eq!(
		format!("{with_volumes:?}"),
		format!("{plain:?}"),
		"the volumes notice changed the error"
	);
	assert!(!with_volumes.to_string().contains("anonymous volumes"));
}
