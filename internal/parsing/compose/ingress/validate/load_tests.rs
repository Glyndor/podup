//! The loader-level checks of `x-podup-ingress:`: the merges, the null spellings,
//! and the whole-file paths a command reads.

use std::path::{Path, PathBuf};

use super::tests::{accepts, error_of, load_error, plain, project, with_marked_service, REFUSAL};
use crate::compose::types::ComposeFile;
use crate::compose::{
	parse_file_with_env_files, parse_file_with_env_files_interp, parse_files_with_env_files,
	parse_files_with_env_files_interp, parse_files_with_project_in,
};
use crate::parse_str;

#[test]
fn an_override_replaces_the_whole_declaration() {
	let yaml = "services:\n  base:\n    image: x\n    x-podup-ingress:\n      policy: \
	            ./base.policy\n      port: 3000\n      publish: \"127.0.0.1:8080\"\n  app:\n    \
	            extends: base\n    x-podup-ingress:\n      policy: ./app.policy\n      port: 4000\n      \
	            publish: \"127.0.0.1:8081\"\n";
	let file = parse_str(yaml).unwrap();
	let spec = file.services["app"]
		.ingress
		.as_ref()
		.expect("the declaration is there");
	assert_eq!(spec.policy, "./app.policy");
	assert_eq!(spec.port, 4000);
	assert_eq!(spec.publish, "127.0.0.1:8081");
}

#[test]
fn a_service_that_declares_nothing_keeps_the_base_declaration() {
	let yaml = "services:\n  base:\n    image: x\n    x-podup-ingress:\n      policy: \
	            ./base.policy\n      port: 3000\n      publish: \"127.0.0.1:8080\"\n  kept:\n    \
	            extends: base\n";
	let file = parse_str(yaml).unwrap();
	let spec = file.services["kept"]
		.ingress
		.as_ref()
		.expect("the declaration is there");
	assert_eq!(spec.policy, "./base.policy");
}

#[test]
fn a_reset_removes_the_declaration() {
	let yaml = "services:\n  base:\n    image: x\n    x-podup-ingress:\n      policy: \
	            ./base.policy\n      port: 3000\n      publish: \"127.0.0.1:8080\"\n  cleared:\n    \
	            extends: base\n    x-podup-ingress: !reset null\n";
	let file = parse_str(yaml).unwrap();
	assert!(file.services["cleared"].ingress.is_none());
}

#[test]
fn a_file_without_the_declaration_still_passes() {
	let mut file: ComposeFile =
		parse_str("services:\n  app:\n    image: x\n").expect("the project parses");
	crate::compose::normalize_default_network(&mut file);
	crate::compose::resolve::validate::validate(&file)
		.expect("a file without the declaration is accepted");
}

/// The three compose files the test suite already loads, none of which
/// declares `x-podup-ingress:`.
const WITHOUT_KEY: [&str; 3] = [
	"tests/fixtures/interpolation/ordinary-config.yml",
	"tests/fixtures/php-deployment/compose.yaml",
	"internal/backends/engine/workload/container/spec_body_fixture.yaml",
];

/// Write `yaml` as the compose file of `dir` and return its path.
fn write_compose(dir: &tempfile::TempDir, yaml: &str) -> PathBuf {
	let path = dir.path().join("compose.yaml");
	std::fs::write(&path, yaml).expect("the compose file is written");
	path
}

/// The message a load that was refused returns.
fn refusal_of(result: crate::error::Result<ComposeFile>) -> String {
	result
		.expect_err("the declaration must be refused")
		.to_string()
}

#[test]
fn a_file_without_the_key_loads_as_before() {
	for rel in WITHOUT_KEY {
		let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(rel);
		let file = parse_file_with_env_files_interp(&path, &[], true)
			.unwrap_or_else(|error| panic!("{rel} must load: {error}"));
		assert!(
			file.services
				.values()
				.all(|service| service.ingress.is_none()),
			"{rel} declares no filter"
		);
	}
}

#[test]
fn a_file_with_the_key_generates_the_filter_on_every_validating_path() {
	let dir = tempfile::tempdir().expect("a temporary directory");
	std::fs::write(
		dir.path().join("ingress.policy"),
		"podup-ingress 1\npublic-host www.example.com\n",
	)
	.expect("the policy is written");
	let path = write_compose(&dir, &plain());
	let paths = [path.clone()];
	let loaded = [
		(
			"parse_files_with_env_files",
			parse_files_with_env_files(&paths, &[]),
		),
		(
			"parse_files_with_env_files_interp",
			parse_files_with_env_files_interp(&paths, &[], true),
		),
		(
			"parse_files_with_project_in",
			parse_files_with_project_in(&paths, &[], true, None, None),
		),
	];
	for (path, result) in loaded {
		let file = result.unwrap_or_else(|error| panic!("{path}: {error}"));
		assert!(file.services.contains_key("app-ingress"), "{path}");
	}
}

#[test]
fn a_non_interpolating_load_skips_the_refusal_as_it_does_today() {
	// Known gap, pinned as it is: a load without interpolation skips the
	// semantic pass (`parsing.rs`, the `if interpolate` block), so the key is
	// accepted there. Closing it is the maintainer's decision.
	let dir = tempfile::tempdir().expect("a temporary directory");
	let path = write_compose(&dir, &plain());
	let file = parse_files_with_project_in(std::slice::from_ref(&path), &[], false, None, None)
		.expect("a non-interpolating load accepts the declaration");
	assert!(file.services["app"].ingress.is_some());
}

#[test]
fn a_single_file_load_skips_the_semantic_pass_as_it_does_today() {
	// Known gap, pinned as it is: the semantic pass runs only inside the
	// multi-file merge (`parsing.rs`, the `if interpolate` block), so the
	// single-file loaders accept the key and every other semantic check
	// too. The CLI reads files through the multi-file loader.
	let dir = tempfile::tempdir().expect("a temporary directory");
	let path = write_compose(&dir, &plain());
	let file =
		parse_file_with_env_files(&path, &[]).expect("a single-file load accepts the declaration");
	assert!(file.services["app"].ingress.is_some());
	let file = parse_file_with_env_files_interp(&path, &[], true)
		.expect("a single-file load accepts the declaration");
	assert!(file.services["app"].ingress.is_some());
}

/// Write each `(name, yaml)` into `dir` and return the paths, in order.
pub(super) fn write_files(dir: &tempfile::TempDir, files: &[(&str, &str)]) -> Vec<PathBuf> {
	files
		.iter()
		.map(|(name, yaml)| {
			let path = dir.path().join(name);
			std::fs::write(&path, yaml).expect("the compose file is written");
			path
		})
		.collect()
}

/// The error the files are refused with, as the multi-file loader reports it.
pub(super) fn files_error(paths: &[PathBuf]) -> String {
	refusal_of(parse_files_with_project_in(paths, &[], true, None, None))
}

#[test]
fn a_null_declaration_is_refused_in_every_spelling() {
	for line in [
		"    x-podup-ingress:\n",
		"    x-podup-ingress: null\n",
		"    x-podup-ingress: ~\n",
	] {
		let yaml = format!("services:\n  app:\n    image: x\n{line}");
		let error = load_error(&yaml);
		assert!(error.contains(REFUSAL), "{line:?}: {error}");
		let error = error_of(&yaml);
		assert!(error.contains(REFUSAL), "{line:?}: {error}");
	}
}

#[test]
fn a_null_declaration_is_refused_through_an_override_file() {
	let dir = tempfile::tempdir().expect("a temporary directory");
	let paths = write_files(
		&dir,
		&[
			("base.yaml", "services:\n  app:\n    image: x\n"),
			("over.yaml", "services:\n  app:\n    x-podup-ingress:\n"),
		],
	);
	let error = files_error(&paths);
	assert!(error.contains(REFUSAL), "{error}");
}

#[test]
fn a_null_declaration_is_refused_through_extends_across_files() {
	let dir = tempfile::tempdir().expect("a temporary directory");
	let paths = write_files(
		&dir,
		&[
			(
				"base.yaml",
				"services:\n  app:\n    image: x\n    x-podup-ingress: null\n",
			),
			(
				"compose.yaml",
				"services:\n  web:\n    extends:\n      file: base.yaml\n      service: app\n",
			),
		],
	);
	let error = files_error(&paths[1..]);
	assert!(
		error.contains("service 'web' x-podup-ingress: a null value declares nothing; remove the key or write the declaration"),
		"{error}"
	);
}

#[test]
fn a_null_declaration_is_refused_through_an_anchor_and_a_merge_key() {
	let anchor = "x-nul: &nul ~\nservices:\n  app:\n    image: x\n    x-podup-ingress: *nul\n";
	let error = load_error(anchor);
	assert!(error.contains(REFUSAL), "{error}");
	let merge = "services:\n  base: &base\n    image: x\n    x-podup-ingress: null\n  app:\n    <<: *base\n";
	let error = load_error(merge);
	assert!(
		error.contains("x-podup-ingress: a null value declares nothing; remove the key or write the declaration"),
		"{error}"
	);
}

#[test]
fn an_explicit_reset_of_a_null_declaration_is_accepted() {
	let dir = tempfile::tempdir().expect("a temporary directory");
	let paths = write_files(
		&dir,
		&[
			(
				"base.yaml",
				"services:\n  app:\n    image: x\n    x-podup-ingress: null\n",
			),
			(
				"over.yaml",
				"services:\n  app:\n    x-podup-ingress: !reset null\n",
			),
		],
	);
	parse_files_with_project_in(&paths, &[], true, None, None)
		.expect("a reset removes the declaration, so the file is accepted");
}

#[test]
fn a_null_declaration_in_an_init_step_is_refused() {
	let yaml = "services:\n  app:\n    image: x\n    pre_start:\n      - image: y\n        x-podup-ingress: null\n";
	let error = load_error(yaml);
	assert!(
		error.contains("service 'app/pre_start[1]' x-podup-ingress: is supported on services only"),
		"{error}"
	);
}

#[test]
fn a_null_declaration_in_a_job_is_refused() {
	let yaml = "services:\n  app:\n    image: x\njobs:\n  j:\n    image: y\n    triggers: {manual: true}\n    x-podup-ingress: null\n";
	let error = load_error(yaml);
	assert!(
		error.contains("job 'j' x-podup-ingress: is supported on services only"),
		"{error}"
	);
}

#[test]
fn an_override_tagged_null_over_a_real_base_is_refused_not_dropped() {
	// `!override null` is a null declaration, not a reset: the file is refused
	// instead of silently losing the base's declaration. Only `!reset` removes.
	let dir = tempfile::tempdir().expect("a temporary directory");
	let paths = write_files(
		&dir,
		&[
			(
				"base.yaml",
				"services:\n  app:\n    image: x\n    x-podup-ingress:\n      policy: ./ingress.policy\n      port: 3000\n      publish: \"127.0.0.1:8080\"\n",
			),
			(
				"over.yaml",
				"services:\n  app:\n    x-podup-ingress: !override null\n",
			),
		],
	);
	let error = files_error(&paths);
	assert!(
		error.contains("service 'app' x-podup-ingress: a null value declares nothing; remove the key or write the declaration"),
		"{error}"
	);
}

#[test]
fn a_service_named_like_the_filter_is_refused() {
	let yaml = format!("{}  app-ingress:\n    image: y\n", plain());
	let error = error_of(&yaml);
	assert!(
		error.contains(
			"service 'app' declares x-podup-ingress, and 'app-ingress' is needed for its ingress \
			 filter: a service with that name is not generated by podup; rename it"
		),
		"{error}"
	);
}

#[test]
fn a_network_named_like_the_filter_network_is_refused() {
	let yaml = format!(
		"{}networks:\n  ingress-in-app:\n    internal: true\n",
		plain()
	);
	let error = error_of(&yaml);
	assert!(
		error.contains(
			"service 'app' declares x-podup-ingress, and 'ingress-in-app' is needed for its \
			 ingress filter: a network with that name is not generated by podup; rename it"
		),
		"{error}"
	);
}

#[test]
fn a_config_named_like_the_filter_config_is_refused() {
	let yaml = format!("{}configs:\n  ingress-app:\n    content: rules\n", plain());
	let error = error_of(&yaml);
	assert!(
		error.contains(
			"service 'app' declares x-podup-ingress, and 'ingress-app' is needed for its ingress \
			 filter: a config with that name is not generated by podup, or differs from it; \
			 rename it"
		),
		"{error}"
	);
}

#[test]
fn a_filter_mark_the_user_wrote_is_refused() {
	let error = error_of(&with_marked_service("app-ingress", "app"));
	assert!(
		error.contains(
			"service 'app' declares x-podup-ingress, and the generated 'app-ingress' in the file differs from what podup would generate now; remove it and load the file again"
		),
		"{error}"
	);
}

#[test]
fn a_filter_mark_on_a_service_named_for_another_owner_is_refused() {
	let error = error_of(&with_marked_service("web-ingress", "app"));
	assert!(
		error.contains(
			"service 'web-ingress' carries x-podup-ingress-proxy for 'app', but a generated filter is named 'app-ingress'; remove the mark"
		),
		"{error}"
	);
}

#[test]
fn a_filter_mark_that_is_not_an_owner_name_is_refused() {
	let yaml = format!(
		"{}  app-ingress:\n    image: y\n    x-podup-ingress-proxy: [app]\n",
		plain()
	);
	let error = error_of(&yaml);
	assert!(
		error.contains(
			"service 'app-ingress' carries x-podup-ingress-proxy with a value that is not an owner name; remove the mark"
		),
		"{error}"
	);
}

#[test]
fn a_mark_naming_another_owner_is_refused_by_its_own_name() {
	let error = error_of(&with_marked_service("app-ingress", "other"));
	assert!(
		error.contains(
			"service 'app-ingress' carries x-podup-ingress-proxy for 'other', but a generated filter is named 'other-ingress'; remove the mark"
		),
		"{error}"
	);
}

#[test]
fn a_network_named_like_the_filter_public_network_is_refused() {
	let yaml = format!(
		"{}networks:\n  ingress-pub-app:\n    internal: true\n",
		plain()
	);
	let error = error_of(&yaml);
	assert!(
		error.contains(
			"service 'app' declares x-podup-ingress, and 'ingress-pub-app' is needed for its ingress filter: a network with that name is not generated by podup; rename it"
		),
		"{error}"
	);
}

#[test]
fn x_podman_pod_that_is_not_a_boolean_is_refused() {
	let error = error_of(&format!("x-podman-pod: \"yes\"\n{}", plain()));
	assert!(
		error.contains("x-podman-pod must be a boolean (expected: true)"),
		"{error}"
	);
}

#[test]
fn x_podman_pod_false_is_accepted() {
	accepts(&format!("x-podman-pod: false\n{}", plain()));
}

#[test]
fn a_ports_entry_of_another_service_on_a_filter_publish_is_refused() {
	let yaml = format!(
		"{}  web:\n    image: y\n    ports: [\"8080:80\"]\n",
		plain()
	);
	let error = error_of(&yaml);
	assert!(
		error.contains(
			"service 'web' ports: host port 8080 is already used by service 'app' x-podup-ingress: publish 127.0.0.1:8080"
		),
		"{error}"
	);
}

#[test]
fn a_ports_entry_with_no_host_ip_clashes_with_an_ipv6_publish() {
	// Decided: a ports entry with no host IP binds every address, both families.
	let yaml = format!(
		"{}  web:\n    image: y\n    ports: [\"8080:80\"]\n",
		project("policy: ./ingress.policy\nport: 3000\npublish: \"[::1]:8080\"")
	);
	let error = error_of(&yaml);
	assert!(
		error.contains("service 'web' ports: host port 8080 is already used by service 'app'"),
		"{error}"
	);
}

#[test]
fn a_ports_entry_on_another_address_or_port_is_accepted() {
	accepts(&format!(
		"{}  web:\n    image: y\n    ports: [\"127.0.0.1:9090:80\"]\n",
		plain()
	));
	accepts(&format!(
		"{}  web:\n    image: y\n    ports: [\"[::1]:8080:80\"]\n",
		plain()
	));
}

#[test]
fn a_ports_entry_with_an_ipv4_mapped_address_is_the_ipv4_address() {
	let yaml = format!(
		"{}  web:\n    image: y\n    ports: [\"[::ffff:127.0.0.1]:8080:80\"]\n",
		plain()
	);
	let error = error_of(&yaml);
	assert!(
		error.contains("service 'web' ports: host port 8080 is already used by service 'app'"),
		"{error}"
	);
}
