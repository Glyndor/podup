//! The image a build-only service is created from: the name its build step gives
//! the image, never a tag the build request asked for.

use super::*;

/// A service with no `image:`, built with the extra tag `myorg/app:latest`, is
/// created from `proj-app:latest`. The daemon has no image under the extra tag's
/// name for the create to find, so the create body must name the build's own tag.
#[tokio::test]
#[cfg(unix)]
async fn a_build_only_service_is_created_from_the_tag_its_build_produced() {
	let fake = fake_routing();
	let engine = engine_for(&fake);
	let file = crate::compose::parse_str(
		"services:\n  app:\n    build:\n      context: .\n      tags: [myorg/app:latest]\n",
	)
	.expect("compose must parse");
	let service = file.services.get("app").unwrap().clone();
	engine
		.create_and_start(
			"proj-app-1",
			"app",
			&service,
			&file,
			true,
			&std::collections::BTreeMap::new(),
		)
		.await
		.expect("create_and_start must succeed against the fake socket");
	let bodies = fake.bodies.lock().unwrap().clone();
	assert_eq!(
		decode_create_body(&bodies)["image"],
		serde_json::json!("proj-app:latest")
	);
}
