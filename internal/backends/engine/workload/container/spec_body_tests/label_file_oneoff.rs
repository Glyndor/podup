//! A replica's `label_file:` cannot make it a one-off: the flag the caller passes
//! is written after the file's labels are merged in.

use super::*;

/// A replica whose label file says `podup.oneoff=true` is created with
/// `podup.oneoff` set to `"false"`.
#[tokio::test]
#[cfg(unix)]
async fn a_replica_whose_label_file_says_one_off_is_not_one() {
	let base = tempfile::tempdir().expect("a temp dir");
	std::fs::write(base.path().join("labels.txt"), "podup.oneoff=true\n").expect("write labels");
	let fake = fake_routing();
	let engine = crate::engine::Engine::with_base_dir(
		fake.client(),
		"proj".to_string(),
		base.path().to_path_buf(),
	);
	let file = crate::compose::parse_str(
		"services:\n  web:\n    image: example/web:1\n    label_file: labels.txt\n",
	)
	.expect("compose must parse");
	let web = file.services.get("web").unwrap().clone();
	engine
		.create_and_start(
			"proj-web-1",
			"web",
			&web,
			&file,
			true,
			&std::collections::BTreeMap::new(),
		)
		.await
		.expect("create_and_start must succeed against the fake socket");
	let bodies = fake.bodies.lock().unwrap().clone();
	assert_eq!(
		decode_create_body(&bodies)["labels"]["podup.oneoff"],
		serde_json::json!("false")
	);
}
