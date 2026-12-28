//! Rows of input and expected result: the merge tags a null
//! declaration can sit under, the same name for a job and a service, the
//! position of a step after a reset, and the `ports:` and `publish:` pairs and
//! the limit values that the rows pin.

use super::load_tests::{files_error, write_files};
use super::tests::{accepts, declaring, error_of, load_error};
use crate::parse_str;

#[test]
fn a_null_declaration_under_an_unknown_tag_is_refused() {
	let error = load_error("services:\n  app:\n    image: x\n    x-podup-ingress: !foo\n");
	assert!(
		error.contains("service 'app' x-podup-ingress: a null value declares nothing; remove the key or write the declaration"),
		"{error}"
	);
}

#[test]
fn a_null_declaration_under_a_misspelt_or_capitalised_tag_is_refused() {
	for tag in ["!Reset", "!overide"] {
		let error = load_error(&format!(
			"services:\n  app:\n    image: x\n    x-podup-ingress: {tag} null\n"
		));
		assert!(
			error.contains("service 'app' x-podup-ingress: a null value declares nothing; remove the key or write the declaration"),
			"{tag}: {error}"
		);
	}
}

#[test]
fn a_tag_over_a_null_inside_a_mapping_is_refused() {
	let error = load_error("services:\n  app:\n    image: x\n    x-podup-ingress: !foo ~\n");
	assert!(
		error.contains("service 'app' x-podup-ingress: a null value declares nothing; remove the key or write the declaration"),
		"{error}"
	);
}

#[test]
fn a_tag_over_an_empty_mapping_does_not_load() {
	let error = parse_str("services:\n  app:\n    image: x\n    x-podup-ingress: !foo {}\n")
		.expect_err("an empty declaration is not a valid one")
		.to_string();
	assert!(error.contains("failed to parse compose file"), "{error}");
}

#[test]
fn a_job_and_a_service_with_one_name_are_refused_before_the_declaration_is_read() {
	// Refused by the loader's namespace rule (`jobs::check_structure`), which runs
	// before the declarations are read, so the scan never sees this file.
	let yaml = "services:\n  web:\n    image: x\n    pre_start:\n      - image: a\njobs:\n  web:\n    image: y\n    triggers: {manual: true}\n    pre_start:\n      - image: z\n        x-podup-ingress: null\n";
	let error = parse_str(yaml)
		.expect_err("one name for a service and a job is refused")
		.to_string();
	assert!(error.contains("share one namespace"), "{error}");
}

#[test]
fn a_null_step_after_a_step_removed_by_reset_is_refused_by_its_own_position() {
	let yaml = "services:\n  app:\n    image: x\n    pre_start:\n      - !reset {image: a}\n      - image: b\n        x-podup-ingress: null\n";
	let error = load_error(yaml);
	assert!(
		error.contains("x-podup-ingress: is supported on services only"),
		"{error}"
	);
	// The reset item stays in the list (its tag is stripped), so the null step is
	// the second item, not the first.
	assert!(error.contains("service 'app/pre_start[2]'"), "{error}");
}

#[test]
fn a_reset_step_removal_leaves_the_null_step_refused() {
	// The same shape with the removed step first: the step kept is the second.
	let yaml = "services:\n  app:\n    image: x\n    pre_start:\n      - image: a\n      - !reset {image: b}\n      - image: c\n        x-podup-ingress: null\n";
	let error = load_error(yaml);
	assert!(
		error.contains("x-podup-ingress: is supported on services only"),
		"{error}"
	);
}

#[test]
fn a_job_named_like_the_filter_of_a_service_is_refused() {
	let yaml = "services:\n  web:\n    image: x\n    x-podup-ingress:\n      policy: ./p\n      port: 3000\n      publish: \"127.0.0.1:8080\"\njobs:\n  web-ingress:\n    image: y\n    triggers: {manual: true}\n";
	let error = error_of(yaml);
	assert!(
		error.contains("'web-ingress' is needed for its ingress filter"),
		"{error}"
	);
}

#[test]
fn a_memory_limit_of_spaces_and_an_empty_cpu_limit_are_unset() {
	accepts(&declaring(
		"policy: ./ingress.policy\nport: 3000\npublish: \"127.0.0.1:8080\"\nmem_limit: \"  \"\ncpus: \"\"",
	));
}

#[test]
fn a_ports_entry_without_a_host_port_is_not_compared() {
	accepts(
		"services:\n  app:\n    image: x\n    x-podup-ingress:\n      policy: ./ingress.policy\n      port: 3000\n      publish: \"127.0.0.1:80\"\n  web:\n    image: y\n    ports: [\"80\"]\n",
	);
	accepts(
		"services:\n  app:\n    image: x\n    x-podup-ingress:\n      policy: ./ingress.policy\n      port: 3000\n      publish: \"127.0.0.1:8080\"\n  web:\n    image: y\n    ports: [\"127.0.0.1::80\"]\n",
	);
}

#[test]
fn a_port_range_that_covers_the_publish_port_is_refused() {
	let error = error_of(
		"services:\n  app:\n    image: x\n    x-podup-ingress:\n      policy: ./ingress.policy\n      port: 3000\n      publish: \"127.0.0.1:8081\"\n  web:\n    image: y\n    ports: [\"8080-8082:80-82\"]\n",
	);
	assert!(
		error.contains("service 'web' ports: host port 8081 is already used by service 'app'"),
		"{error}"
	);
}

#[test]
fn a_reset_on_a_step_key_is_a_removal_and_loads() {
	accepts("services:\n  app:\n    image: x\n    pre_start:\n      - image: y\n        x-podup-ingress: !reset null\n");
}

#[test]
fn an_ipv4_wildcard_port_does_not_reach_an_ipv6_publish() {
	accepts(
		"services:\n  app:\n    image: x\n    x-podup-ingress:\n      policy: ./ingress.policy\n      port: 3000\n      publish: \"[::1]:8080\"\n  web:\n    image: y\n    ports: [\"0.0.0.0:8080:80\"]\n",
	);
}

#[test]
fn a_step_of_an_extending_service_is_named_after_the_base_steps() {
	let error = load_error(
		"services:\n  base:\n    image: x\n    pre_start:\n      - image: b\n  app:\n    extends: base\n    pre_start:\n      - image: y\n        x-podup-ingress: null\n",
	);
	assert!(
		error.contains("service 'app/pre_start[2]' x-podup-ingress: is supported on services only"),
		"{error}"
	);
}

#[test]
fn a_publish_written_second_is_refused_naming_the_first_publisher() {
	let error = error_of(
		"services:\n  web:\n    image: y\n    x-podup-ingress:\n      policy: ./w.policy\n      port: 4000\n      publish: \"127.0.0.1:8080\"\n  app:\n    image: x\n    x-podup-ingress:\n      policy: ./a.policy\n      port: 3000\n      publish: \"127.0.0.1:8080\"\n",
	);
	assert!(
		error.contains("service 'app' x-podup-ingress: publish 127.0.0.1:8080 is already used by service 'web'"),
		"{error}"
	);
}

#[test]
fn an_ipv6_wildcard_port_of_another_service_clashes_with_an_ipv4_publish() {
	let error = error_of(
		"services:\n  app:\n    image: x\n    x-podup-ingress:\n      policy: ./ingress.policy\n      port: 3000\n      publish: \"127.0.0.1:8080\"\n  web:\n    image: y\n    ports: [\"[::]:8080:80\"]\n",
	);
	assert!(
		error.contains("service 'web' ports: host port 8080 is already used by service 'app'"),
		"{error}"
	);
}

#[test]
fn an_ipv4_wildcard_port_of_another_service_clashes_with_an_ipv4_publish() {
	let error = error_of(
		"services:\n  app:\n    image: x\n    x-podup-ingress:\n      policy: ./ingress.policy\n      port: 3000\n      publish: \"127.0.0.1:8080\"\n  web:\n    image: y\n    ports: [\"0.0.0.0:8080:80\"]\n",
	);
	assert!(
		error.contains("service 'web' ports: host port 8080 is already used by service 'app'"),
		"{error}"
	);
}

#[test]
fn a_negative_cpu_limit_is_refused() {
	let error = error_of(&declaring(
		"policy: ./ingress.policy\nport: 3000\npublish: \"127.0.0.1:8080\"\ncpus: \"-1\"",
	));
	assert!(
		error.contains("cpus \"-1\" is not a valid CPU count"),
		"{error}"
	);
}

#[test]
fn a_pack_word_is_compared_case_sensitively() {
	let error = error_of(&declaring(
		"policy: ./ingress.policy\nport: 3000\npublish: \"127.0.0.1:8080\"\npack: None",
	));
	assert!(
		error.contains("pack must be none or {name, version, digest}"),
		"{error}"
	);
}

#[test]
fn a_base_null_declaration_is_not_dropped_by_an_override_declaration() {
	let dir = tempfile::tempdir().expect("a temporary directory");
	let paths = write_files(
		&dir,
		&[
			("base.yaml", "services:\n  app:\n    image: x\n    x-podup-ingress: null\n"),
			(
				"over.yaml",
				"services:\n  app:\n    x-podup-ingress:\n      policy: ./ingress.policy\n      port: 3000\n      publish: \"127.0.0.1:8081\"\n",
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
fn a_whole_ipv6_wildcard_publish_on_its_own_is_accepted() {
	accepts(&declaring(
		"policy: ./ingress.policy\nport: 3000\npublish: \"[::]:8080\"",
	));
}

#[test]
fn a_real_declaration_in_a_job_init_step_is_refused_naming_the_step() {
	let error = load_error(
		"services:\n  app:\n    image: x\njobs:\n  backup:\n    image: y\n    triggers: {manual: true}\n    pre_start:\n      - image: z\n        x-podup-ingress:\n          policy: ./ingress.policy\n          port: 3000\n          publish: \"127.0.0.1:8080\"\n",
	);
	assert!(error.contains("backup/pre_start"), "{error}");
	assert!(
		error.contains("x-podup-ingress: is supported on services only"),
		"{error}"
	);
}

#[test]
fn a_real_declaration_in_a_service_init_step_is_refused_naming_the_step() {
	let error = load_error(
		"services:\n  app:\n    image: x\n    pre_start:\n      - image: z\n        x-podup-ingress:\n          policy: ./ingress.policy\n          port: 3000\n          publish: \"127.0.0.1:8080\"\n",
	);
	assert!(
		error.contains("service 'app/pre_start[1]' x-podup-ingress: is supported on services only"),
		"{error}"
	);
}

#[test]
fn a_mark_without_any_declaration_is_refused() {
	let error =
		error_of("services:\n  app-ingress:\n    image: y\n    x-podup-ingress-proxy: app\n");
	assert!(
		error.contains(
			"service 'app-ingress' is a generated ingress filter of 'app', which no longer declares x-podup-ingress; remove the generated artifacts 'app-ingress' explicitly"
		),
		"{error}"
	);
}

const APP_PUBLISHING_WILDCARD: &str = "services:\n  app:\n    image: x\n    x-podup-ingress:\n      policy: ./ingress.policy\n      port: 3000\n      publish: \"0.0.0.0:8080\"\n";

#[test]
fn a_wildcard_publish_clashes_with_a_specific_port_of_another_service() {
	let error = error_of(&format!(
		"{APP_PUBLISHING_WILDCARD}  web:\n    image: y\n    ports: [\"127.0.0.2:8080:80\"]\n"
	));
	assert!(
		error.contains("service 'web' ports: host port 8080 is already used by service 'app' x-podup-ingress: publish 0.0.0.0:8080"),
		"{error}"
	);
}

#[test]
fn a_wildcard_publish_clashes_with_a_long_form_port_of_another_service() {
	let error = error_of(
		"services:\n  app:\n    image: x\n    x-podup-ingress:\n      policy: ./ingress.policy\n      port: 3000\n      publish: \"127.0.0.1:8080\"\n  web:\n    image: y\n    ports: [{target: 80, published: \"8080\", host_ip: \"127.0.0.1\"}]\n",
	);
	assert!(
		error.contains("service 'web' ports: host port 8080 is already used by service 'app' x-podup-ingress: publish 127.0.0.1:8080"),
		"{error}"
	);
}

#[test]
fn an_ipv6_wildcard_publish_clashes_with_a_specific_port_of_another_service() {
	let error = error_of(
		"services:\n  app:\n    image: x\n    x-podup-ingress:\n      policy: ./ingress.policy\n      port: 3000\n      publish: \"[::]:8080\"\n  web:\n    image: y\n    ports: [\"127.0.0.2:8080:80\"]\n",
	);
	assert!(
		error.contains("x-podup-ingress: publish [::]:8080"),
		"{error}"
	);
}

#[test]
fn two_wildcard_publishes_of_different_families_on_one_port_clash() {
	let error = error_of(&format!(
		"{APP_PUBLISHING_WILDCARD}  web:\n    image: y\n    x-podup-ingress:\n      policy: ./ingress.policy\n      port: 3001\n      publish: \"[::]:8080\"\n"
	));
	assert!(
		error.contains("publish [::]:8080 is already used by service 'app'"),
		"{error}"
	);
}

#[test]
fn an_empty_ports_list_beside_a_declaration_is_accepted() {
	accepts(
		"services:\n  app:\n    image: x\n    ports: []\n    x-podup-ingress:\n      policy: ./ingress.policy\n      port: 3000\n      publish: \"127.0.0.1:8080\"\n",
	);
}
