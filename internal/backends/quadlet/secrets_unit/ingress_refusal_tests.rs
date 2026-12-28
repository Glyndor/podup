//! The Quadlet export refuses a file whose generated ingress filter would
//! mount inline content, and accepts a file without a declaration.

use crate::backends::quadlet::validate_for_quadlet as validate;
use crate::compose::types::ComposeFile;
use crate::parse_str;

/// A policy file the operator wrote.
const POLICY: &str = "podup-ingress 1\npublic-host www.example.com\n";

/// A project with one service that declares the filter.
const ONE_SERVICE: &str = "services:
  app:
    image: x
    networks: [inside]
    x-podup-ingress:
      policy: ./ingress.policy
      port: 3000
      publish: \"127.0.0.1:8080\"
networks:
  inside:
    internal: true
";

/// The file with the filter generated, the way the loader writes it.
fn loaded(yaml: &str) -> ComposeFile {
	let dir = tempfile::tempdir().expect("tempdir");
	std::fs::write(dir.path().join("ingress.policy"), POLICY).expect("write the policy");
	let mut file = parse_str(yaml).expect("the project parses");
	crate::compose::normalize_default_network(&mut file);
	crate::compose::ingress::add_ingress(&mut file, dir.path()).expect("the filter is generated");
	file
}

#[test]
fn a_declared_filter_is_refused_by_the_export() {
	let file = loaded(ONE_SERVICE);
	let err = validate(&file)
		.expect_err("the filter mounts inline content")
		.to_string();
	assert!(err.contains("'app'"), "{err}");
	assert!(err.contains("declares x-podup-ingress"), "{err}");
	assert!(err.contains("Quadlet"), "{err}");
}

#[test]
fn the_generated_filter_is_refused_by_the_export_and_named() {
	// The declaring service is refused first, so the declaration is taken
	// away here: the filter alone must be refused and named.
	let mut file = loaded(ONE_SERVICE);
	assert!(file.services.contains_key("app-ingress"));
	file.services.get_mut("app").expect("the service").ingress = None;
	let err = validate(&file)
		.expect_err("the filter mounts inline content")
		.to_string();
	assert!(err.contains("'app-ingress'"), "{err}");
	assert!(err.contains("is a generated ingress filter"), "{err}");
}

/// A file with one job, parsed as written. The loader refuses an ingress
/// declaration on a job, so the tests below set the field on the parsed value.
fn one_job() -> ComposeFile {
	parse_str("jobs:\n  backup:\n    image: x\n    triggers: {manual: true}\n")
		.expect("the project parses")
}

#[test]
fn a_job_carrying_the_filter_mark_is_refused_and_named() {
	let mut file = one_job();
	file.jobs
		.get_mut("backup")
		.expect("the job")
		.service
		.unknown
		.insert(
			crate::compose::ingress::MARK.to_string(),
			serde_yaml::Value::String("app".to_string()),
		);
	let err = validate(&file)
		.expect_err("a job marked as a filter is refused")
		.to_string();
	assert!(err.contains("'backup'"), "{err}");
	assert!(err.contains("is a generated ingress filter"), "{err}");
}

#[test]
fn a_job_with_an_ingress_declaration_is_refused_and_named() {
	let mut file = one_job();
	file.jobs
		.get_mut("backup")
		.expect("the job")
		.service
		.ingress = Some(
		serde_yaml::from_str("policy: ./ingress.policy\nport: 3000\npublish: \"127.0.0.1:8080\"\n")
			.expect("the declaration parses"),
	);
	let err = validate(&file)
		.expect_err("a job declaring the filter is refused")
		.to_string();
	assert!(err.contains("'backup'"), "{err}");
	assert!(err.contains("declares x-podup-ingress"), "{err}");
}

#[test]
fn a_job_init_step_declaring_the_filter_is_refused_by_the_export_and_named() {
	let file = parse_str(
		"jobs:\n  backup:\n    image: x\n    triggers: {manual: true}\n    pre_start:\n      - image: y\n        x-podup-ingress:\n          policy: ./ingress.policy\n          port: 3000\n          publish: \"127.0.0.1:8080\"\n",
	)
	.expect("the project parses");
	let err = validate(&file)
		.expect_err("an init step declaring the filter is refused")
		.to_string();
	assert!(err.contains("'backup/pre_start"), "{err}");
	assert!(err.contains("declares x-podup-ingress"), "{err}");
}

#[test]
fn a_hardened_service_declaring_the_filter_is_refused_by_the_export() {
	let file = parse_str(&ONE_SERVICE.replacen(
		"    networks: [inside]\n",
		"    networks: [inside]\n    x-podup-profile: hardened\n",
		1,
	))
	.expect("the project parses");
	let err = crate::backends::quadlet::refuse_unexportable(&file)
		.expect_err("the hardened filter mounts inline content")
		.to_string();
	assert!(err.contains("'app'"), "{err}");
	assert!(err.contains("declares x-podup-ingress"), "{err}");
}

#[test]
fn a_file_without_a_declaration_is_accepted() {
	let file = loaded("services:\n  app:\n    image: x\nnetworks: {}\n");
	validate(&file).expect("a file without a declaration is accepted");
}
