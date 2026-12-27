use super::{is_remote_context, looks_like_secret, primary_build_tag};

#[test]
fn looks_like_secret_flags_sensitive_names_only() {
	for name in [
		"DB_PASSWORD",
		"api_token",
		"MySecret",
		"AWS_API_KEY",
		"private_key",
	] {
		assert!(looks_like_secret(name), "{name} should be flagged");
	}
	for name in ["VERSION", "BUILD_DATE", "PUBLIC_KEY", "PORT", "RUST_LOG"] {
		assert!(!looks_like_secret(name), "{name} should not be flagged");
	}
}

#[test]
fn remote_context_detection() {
	assert!(is_remote_context("https://github.com/user/repo.git"));
	assert!(is_remote_context("git://example.com/repo.git"));
	assert!(is_remote_context("git@github.com:user/repo.git"));
	assert!(!is_remote_context("."));
	assert!(!is_remote_context("./build"));
	assert!(!is_remote_context("/abs/path"));
}

#[test]
fn primary_tag_prefers_explicit_image() {
	assert_eq!(
		primary_build_tag("proj", "app", Some("myimage:2.0")),
		"myimage:2.0"
	);
}

/// The `build.tags` of a service without `image:` are extra names, so the
/// image the service is known by is the project-scoped one, not the first tag.
#[test]
fn build_tags_do_not_name_the_image_when_image_is_unset() {
	let file = crate::parse_str(
		"services:\n  app:\n    build:\n      context: .\n      tags: [registry/app:1.0, registry/app:latest]\n",
	)
	.expect("the fixture parses");
	assert_eq!(
		crate::service_image_name("proj", "app", &file.services["app"]).as_deref(),
		Some("proj-app:latest")
	);
}

#[test]
fn primary_tag_falls_back_to_project_scoped_latest() {
	// Build-only services (no `image:`) are namespaced by project so two
	// projects sharing a service name don't clobber each other's image.
	assert_eq!(primary_build_tag("proj", "app", None), "proj-app:latest");
	assert_eq!(primary_build_tag("other", "app", None), "other-app:latest");
}
