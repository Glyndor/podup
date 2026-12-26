//! Pure unit tests for the build-path image-name normalisation
//! helpers.
//!
//! The pure normalisation rule lives in
//! [`crate::libpod::normalize::normalize_docker_reference`] and is
//! tested there. This file pins the wire-shaped half: picking the
//! matching `RepoTags` entry from a local-image inspect response
//! when the input already resolves to a local image. The match
//! function is the one decision a unit test can drive without a
//! live socket.

use crate::engine::build::names::normalize::match_repo_tag;

#[test]
fn matches_when_input_tag_suffix_is_present() {
	let tags = vec![
		"docker.io/library/alpine:3.20".to_string(),
		"localhost/proj/app:v1".to_string(),
	];
	assert_eq!(
		match_repo_tag(&tags, "proj/app:v1"),
		Some("localhost/proj/app:v1"),
		"the input `proj/app:v1` must pick the RepoTag that ends with `:v1` (the \
		 daemon already resolved the name; the build must keep the same canonical form)"
	);
}

#[test]
fn matches_when_input_has_no_tag() {
	// A name without a tag means its `latest` tag, so the `latest` alias is the
	// one that matches, whatever order the aliases are listed in.
	let tags = vec![
		"docker.io/library/alpine:3.20".to_string(),
		"docker.io/library/alpine:latest".to_string(),
	];
	assert_eq!(
		match_repo_tag(&tags, "alpine"),
		Some("docker.io/library/alpine:latest"),
		"a bare-name input must match the `latest` RepoTag of its repository"
	);
}

#[test]
fn untagged_name_does_not_take_another_tag_of_its_repository() {
	let tags = vec!["docker.io/library/alpine:3.20".to_string()];
	assert_eq!(
		match_repo_tag(&tags, "alpine"),
		None,
		"a bare-name input with no `latest` alias must fall back to the pure normalisation"
	);
}

#[test]
fn untagged_name_takes_the_latest_alias_not_the_first_one() {
	let tags = vec![
		"registry.corp/myapp:1.0".to_string(),
		"docker.io/library/myapp:latest".to_string(),
	];
	assert_eq!(
		match_repo_tag(&tags, "myapp"),
		Some("docker.io/library/myapp:latest"),
		"a bare-name input must not be retagged as the release tag listed first"
	);
}

#[test]
fn empty_repo_tags_yields_none() {
	let tags: Vec<String> = Vec::new();
	assert!(
		match_repo_tag(&tags, "anything").is_none(),
		"an empty RepoTags list must produce no match; the caller then falls back to \
		 the pure normalisation rule"
	);
}

#[test]
fn picks_first_matching_tag_when_multiple_match() {
	// Two RepoTags both end with `:v1`. The first one wins so the
	// result is deterministic on the same local storage state.
	let tags = vec![
		"docker.io/proj/app:v1".to_string(),
		"localhost/proj/app:v1".to_string(),
	];
	assert_eq!(
		match_repo_tag(&tags, "proj/app:v1"),
		Some("docker.io/proj/app:v1"),
		"the first matching RepoTag wins; the wire-shape contract is deterministic"
	);
}

#[test]
fn qualified_reference_does_not_select_another_repository_with_the_same_tag() {
	let tags = vec![
		"a.example/other/app:v1".to_string(),
		"z.example/team/app:v1".to_string(),
	];
	assert_eq!(
		match_repo_tag(&tags, "z.example/team/app:v1"),
		Some("z.example/team/app:v1")
	);
}

#[test]
fn qualified_reference_does_not_fall_back_to_an_unrelated_alias() {
	let tags = vec!["a.example/other/app:v1".to_string()];
	assert_eq!(match_repo_tag(&tags, "z.example/team/app:v1"), None);
}

#[test]
fn short_tagged_reference_matches_the_repository_too() {
	let tags = vec![
		"a.example/other/app:v1".to_string(),
		"localhost/team/app:v1".to_string(),
	];
	assert_eq!(
		match_repo_tag(&tags, "team/app:v1"),
		Some("localhost/team/app:v1")
	);
	assert_eq!(match_repo_tag(&tags, "missing/app:v1"), None);
}

#[test]
fn registry_port_is_not_a_tag_separator() {
	let tags = vec![
		"host:5000/other/app:v1".to_string(),
		"host:5000/team/app:v1".to_string(),
	];
	assert_eq!(
		match_repo_tag(&tags, "host:5000/team/app:v1"),
		Some("host:5000/team/app:v1")
	);
	assert_eq!(match_repo_tag(&tags, "host:5000/team/app"), None);
}
