//! Where the policy of a declaration is read from, what a replica count does to
//! the filter, and how an extended file's declaration is read.

use std::path::PathBuf;

use super::load_tests::{files_error, write_files};
use crate::compose::types::ComposeFile;

/// A policy that holds a valid header and one public host.
const POLICY: &str = "podup-ingress 1\npublic-host www.example.com\n";

/// Load `paths` as one project, and panic when they are refused.
fn loaded(paths: &[PathBuf]) -> ComposeFile {
	crate::compose::parse_files_with_project_in(paths, &[], true, None, None)
		.unwrap_or_else(|error| panic!("the project must load: {error}"))
}

/// The effective policy text of the filter of `owner`, read from its config.
fn policy_of(file: &ComposeFile, owner: &str) -> String {
	file.configs[&crate::compose::ingress::config_name(owner)]
		.content
		.clone()
		.expect("the generated config carries the policy text")
}

/// One service that declares the filter with `policy` as its policy path.
fn declaring(policy: &str) -> String {
	format!(
		"services:\n  app:\n    image: x\n    x-podup-ingress:\n      policy: {policy}\n      port: 3000\n      publish: \"127.0.0.1:8080\"\n"
	)
}

#[test]
fn an_absolute_policy_path_is_read_from_where_it_points() {
	let dir = tempfile::tempdir().expect("a temporary directory");
	let elsewhere = tempfile::tempdir().expect("a second temporary directory");
	let policy = elsewhere.path().join("ingress.policy");
	std::fs::write(&policy, POLICY).expect("the policy is written");
	// Single quotes: a Windows path has backslashes, which a double-quoted YAML
	// scalar would read as escapes.
	let yaml = declaring(&format!("'{}'", policy.display()));
	let paths = write_files(&dir, &[("compose.yaml", &yaml)]);
	let file = loaded(&paths);
	assert!(
		policy_of(&file, "app").contains("\npublic-host www.example.com\n"),
		"the policy is the file the absolute path names"
	);
}

#[test]
fn a_policy_path_that_climbs_out_of_the_project_directory_is_read_there() {
	let dir = tempfile::tempdir().expect("a temporary directory");
	std::fs::create_dir_all(dir.path().join("sub")).expect("the subdirectory is made");
	std::fs::write(dir.path().join("ingress.policy"), POLICY).expect("the policy is written");
	let paths = write_files(
		&dir,
		&[("sub/compose.yaml", &declaring("../ingress.policy"))],
	);
	let file = loaded(&paths);
	assert!(
		policy_of(&file, "app").contains("\npublic-host www.example.com\n"),
		"the policy is the parent's file, as env_file and configs read theirs"
	);
}

#[test]
fn a_declaration_from_an_extended_file_reads_its_policy_beside_that_file() {
	let dir = tempfile::tempdir().expect("a temporary directory");
	std::fs::create_dir_all(dir.path().join("sub")).expect("the subdirectory is made");
	std::fs::write(dir.path().join("sub/ingress.policy"), POLICY)
		.expect("the policy is written beside the extended file");
	let paths = write_files(
		&dir,
		&[
			("sub/base.yaml", &declaring("./ingress.policy")),
			(
				"compose.yaml",
				"services:\n  web:\n    extends:\n      file: sub/base.yaml\n      service: app\n",
			),
		],
	);
	let file = loaded(&paths[1..]);
	assert!(
		policy_of(&file, "web").contains("\npublic-host www.example.com\n"),
		"the policy is read beside the file that declares it, as its env files are"
	);
}

#[test]
fn a_replicated_declaring_service_keeps_one_filter_that_calls_the_service_by_name() {
	for replicas in ["scale: 2", "deploy:\n      replicas: 2"] {
		let dir = tempfile::tempdir().expect("a temporary directory");
		std::fs::write(dir.path().join("ingress.policy"), POLICY).expect("the policy is written");
		let yaml = declaring("./ingress.policy").replacen(
			"    image: x\n",
			&format!("    image: x\n    {replicas}\n"),
			1,
		);
		let paths = write_files(&dir, &[("compose.yaml", &yaml)]);
		let file = loaded(&paths);
		let app = &file.services["app"];
		assert!(
			app.scale == Some(2) || app.deploy.as_ref().and_then(|d| d.replicas) == Some(2),
			"{replicas}: the service keeps its two replicas"
		);
		let filters = file
			.services
			.keys()
			.filter(|name| name.ends_with("-ingress"))
			.count();
		assert_eq!(filters, 1, "{replicas}: one filter, not one per replica");
		assert!(
			file.services["app-ingress"].scale.is_none(),
			"{replicas}: the filter itself runs once"
		);
		assert!(
			policy_of(&file, "app").contains("\nupstream app 3000\n"),
			"{replicas}: the filter reaches the replicas by the service name"
		);
	}
}

#[test]
fn a_valid_override_of_a_null_base_declaration_is_refused_not_merged() {
	let dir = tempfile::tempdir().expect("a temporary directory");
	std::fs::write(dir.path().join("ingress.policy"), POLICY).expect("the policy is written");
	let paths = write_files(
		&dir,
		&[
			(
				"base.yaml",
				"services:\n  app:\n    image: x\n    x-podup-ingress: null\n",
			),
			(
				"compose.yaml",
				"services:\n  web:\n    extends:\n      file: base.yaml\n      service: app\n    x-podup-ingress:\n      policy: ./ingress.policy\n      port: 3000\n      publish: \"127.0.0.1:8080\"\n",
			),
		],
	);
	let error = files_error(&paths[1..]);
	assert!(
		error.contains("service 'web' x-podup-ingress: a null value declares nothing"),
		"{error}"
	);
}
