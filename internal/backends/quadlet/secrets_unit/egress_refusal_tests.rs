//! The Quadlet export refuses a file whose generated egress proxy would mount
//! inline content, and accepts a file without a declaration.

use crate::backends::quadlet::validate_for_quadlet as validate;
use crate::compose::egress::add_proxies;
use crate::compose::types::ComposeFile;
use crate::parse_str;

fn loaded(yaml: &str) -> ComposeFile {
	let mut file = parse_str(yaml).unwrap();
	crate::compose::normalize_default_network(&mut file);
	add_proxies(&mut file).unwrap();
	file
}

#[test]
fn a_declared_egress_list_is_refused_by_the_export() {
	let file = loaded(
		"services:
  app:
    image: x
    networks: [inside]
    x-podup-egress:
      - host: example.com
networks:
  inside:
    internal: true
",
	);
	let err = validate(&file)
		.expect_err("the proxy mounts inline content")
		.to_string();
	assert!(err.contains("'app'"), "{err}");
	assert!(err.contains("Quadlet"), "{err}");
}

#[test]
fn a_job_init_step_declaring_a_list_is_refused_by_the_export_and_named() {
	let file = crate::parse_str(
		"jobs:\n  backup:\n    image: x\n    triggers: {manual: true}\n    pre_start:\n      - image: y\n        x-podup-egress:\n          - host: example.com\n",
	)
	.unwrap();
	let err = validate(&file)
		.expect_err("an init step with a list is refused")
		.to_string();
	assert!(err.contains("'backup/pre_start"), "{err}");
	assert!(err.contains("declares x-podup-egress"), "{err}");
}

#[test]
fn a_file_without_a_declaration_is_accepted() {
	let file = loaded(
		"services:
  app:
    image: x
networks: {}
",
	);
	validate(&file).unwrap();
}

#[test]
fn a_job_with_a_declared_list_is_refused_by_the_export_and_named() {
	let file = crate::parse_str(
		"jobs:\n  backup:\n    image: x\n    triggers: {manual: true}\n    x-podup-egress:\n      - host: example.com\n",
	)
	.unwrap();
	let err = validate(&file)
		.expect_err("a job with a list is refused")
		.to_string();
	assert!(err.contains("'backup'"), "{err}");
}
