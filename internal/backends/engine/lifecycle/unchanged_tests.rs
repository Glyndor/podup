//! Whether `up` leaves a container in place when its service mounts a relative
//! host path.
//!
//! The config hash holds a bind source as it is written. A relative source
//! resolves against the directory the project runs from, which the hash does not
//! hold, so a container made from another directory is replaced.

use std::collections::HashMap;

use crate::engine::fake_podman;
use crate::engine::lifecycle::{ExistingContainer, ResolvedImage};
use crate::engine::Engine;

const HASH: &str = "hash-of-the-definition";
const IMAGE_ID: &str = "sha256:abc";

/// Whether `unchanged` keeps `web`'s container, which carries `working_dir` as its
/// recorded directory, when `up` runs from `base` with `yaml` as the definition.
#[cfg(unix)]
async fn kept(yaml: &str, base: &std::path::Path, working_dir: Option<String>) -> bool {
	use crate::engine::fake_podman;
	let fake = fake_podman::start(|method, target| {
		if method == "GET" && target.contains("/images/") && target.ends_with("/json") {
			(200, format!(r#"{{"Id":"{IMAGE_ID}"}}"#))
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), base.to_path_buf());
	let file = crate::parse_str(yaml).expect("the compose file must parse");
	let existing = HashMap::from([(
		"proj-web-1".to_string(),
		ExistingContainer {
			config_hash: Some(HASH.to_string()),
			image_id: IMAGE_ID.to_string(),
			service: Some("web".to_string()),
			oneoff: false,
			pod_name: String::new(),
			working_dir,
		},
	)]);
	engine
		.unchanged(
			"proj-web-1",
			"web",
			&file.services["web"],
			&existing,
			HASH,
			&ResolvedImage::new(),
		)
		.await
		.expect("the image answers the comparison")
}

const RELATIVE: &str = "services:\n  web:\n    image: img\n    volumes:\n      - ./conf:/etc/app\n";

/// A relative bind resolves against the directory `up` runs from. A container
/// created from `releases/1` mounts `releases/1/conf`, so `up` from `releases/2`
/// with the same file must replace it, since the hash cannot tell the two apart.
#[cfg(unix)]
#[tokio::test]
async fn a_relative_bind_from_another_directory_is_replaced() {
	let from = tempfile::tempdir().expect("tempdir");
	let here = tempfile::tempdir().expect("tempdir");
	let recorded = Engine::with_base_dir(
		crate::libpod::Client::new("unused"),
		"proj".into(),
		from.path().to_path_buf(),
	)
	.working_dir_label();
	assert!(
		!kept(RELATIVE, here.path(), Some(recorded)).await,
		"a container made from another directory must be replaced"
	);
}

/// The control: a container made from the directory `up` runs from is kept, as
/// it was before the record of the directory was read.
#[cfg(unix)]
#[tokio::test]
async fn a_relative_bind_from_the_same_directory_is_kept() {
	let here = tempfile::tempdir().expect("tempdir");
	let own = Engine::with_base_dir(
		crate::libpod::Client::new("unused"),
		"proj".into(),
		here.path().to_path_buf(),
	)
	.working_dir_label();
	assert!(kept(RELATIVE, here.path(), Some(own)).await);
}

/// The control: a service whose binds are all absolute does not depend on the
/// directory, so a different recorded directory changes nothing.
#[cfg(unix)]
#[tokio::test]
async fn a_service_with_absolute_binds_is_kept_whatever_the_directory() {
	let here = tempfile::tempdir().expect("tempdir");
	let absolute = "services:\n  web:\n    image: img\n    volumes:\n      - /srv/data:/data\n";
	assert!(kept(absolute, here.path(), Some("/elsewhere".to_string())).await);
}

/// The control: a container from before the directory label existed has nothing
/// to compare, and is kept as it always was.
#[cfg(unix)]
#[tokio::test]
async fn a_container_without_the_directory_label_is_kept() {
	let here = tempfile::tempdir().expect("tempdir");
	assert!(kept(RELATIVE, here.path(), None).await);
}

const LONG_RELATIVE: &str = "services:\n  web:\n    image: img\n    volumes:\n      - type: bind\n        source: ./conf\n        target: /etc/app\n";

/// An existing container built from the given recorded fields.
#[cfg(unix)]
fn container(hash: &str, image_id: &str, working_dir: Option<String>) -> ExistingContainer {
	ExistingContainer {
		config_hash: Some(hash.to_string()),
		image_id: image_id.to_string(),
		service: Some("web".to_string()),
		oneoff: false,
		pod_name: String::new(),
		working_dir,
	}
}

/// A failed inspect of the service's image is not kept: the first comparison
/// fails, and the next replica sharing the same cell asks again.
#[cfg(unix)]
#[tokio::test]
async fn a_failed_image_inspect_is_asked_again_by_the_next_replica() {
	use std::sync::atomic::{AtomicUsize, Ordering};
	use std::sync::Arc;

	let calls = Arc::new(AtomicUsize::new(0));
	let counter = calls.clone();
	let fake = fake_podman::start(move |method, target| {
		if method == "GET" && target.contains("/images/") && target.ends_with("/json") {
			if counter.fetch_add(1, Ordering::SeqCst) == 0 {
				(500, r#"{"message":"boom"}"#.to_string())
			} else {
				(200, format!(r#"{{"Id":"{IMAGE_ID}"}}"#))
			}
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let base = tempfile::tempdir().expect("tempdir");
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), base.path().to_path_buf());
	let file = crate::parse_str("services:\n  web:\n    image: img\n").expect("parse");
	let existing = HashMap::from([("proj-web-1".to_string(), container(HASH, IMAGE_ID, None))]);
	let resolved = ResolvedImage::new();

	let first = engine
		.unchanged(
			"proj-web-1",
			"web",
			&file.services["web"],
			&existing,
			HASH,
			&resolved,
		)
		.await;
	assert!(first.is_err(), "a refused inspect must fail the comparison");

	let second = engine
		.unchanged(
			"proj-web-1",
			"web",
			&file.services["web"],
			&existing,
			HASH,
			&resolved,
		)
		.await
		.expect("the next replica asks again and gets the answer");
	assert!(
		second,
		"the answer of the second inspect must keep the container"
	);
	assert_eq!(calls.load(Ordering::SeqCst), 2);
}

/// A container with no recorded image, or one made from another definition, is
/// replaced, whatever the image answers.
#[cfg(unix)]
#[tokio::test]
async fn a_container_without_an_image_id_or_with_another_hash_is_replaced() {
	let fake = fake_podman::start(|method, target| {
		if method == "GET" && target.contains("/images/") && target.ends_with("/json") {
			(200, format!(r#"{{"Id":"{IMAGE_ID}"}}"#))
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let base = tempfile::tempdir().expect("tempdir");
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), base.path().to_path_buf());
	let file = crate::parse_str("services:\n  web:\n    image: img\n").expect("parse");
	for (hash, image_id) in [(HASH, ""), ("other-hash", IMAGE_ID)] {
		let existing = HashMap::from([("proj-web-1".to_string(), container(hash, image_id, None))]);
		let kept = engine
			.unchanged(
				"proj-web-1",
				"web",
				&file.services["web"],
				&existing,
				HASH,
				&ResolvedImage::new(),
			)
			.await
			.expect("the comparison answers");
		assert!(
			!kept,
			"hash {hash:?} with image {image_id:?} must be replaced"
		);
	}
}

/// A relative bind written in the long form is checked against the directory
/// the container was made from, as the short form is.
#[cfg(unix)]
#[tokio::test]
async fn a_relative_bind_in_long_form_is_checked_against_its_directory() {
	let here = tempfile::tempdir().expect("tempdir");
	let own = Engine::with_base_dir(
		crate::libpod::Client::new("unused"),
		"proj".into(),
		here.path().to_path_buf(),
	)
	.working_dir_label();
	assert!(kept(LONG_RELATIVE, here.path(), Some(own)).await);
	assert!(
		!kept(LONG_RELATIVE, here.path(), Some("/elsewhere".to_string())).await,
		"a long-form relative bind made from another directory must be replaced"
	);
}
