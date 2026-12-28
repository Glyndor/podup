//! The shapes a null `x-podup-ingress:` can take on its way to a service: merge
//! tags at each level, anchors, merge keys, `extends:`, `include:` and a key
//! written twice, and the `ports:` of the other containers against the published
//! addresses. Each null shape must be refused, or be a reset the operator asked for.

use super::load_tests::{files_error, write_files};
use super::tests::{accepts, error_of, load_error, plain};
use crate::compose::normalize_default_network;
use crate::compose::parse_files_with_project_in;
use crate::compose::types::ComposeFile;
use crate::parse_str;

/// The result of loading `yaml` as the loader does: its error, or its file.
fn outcome(yaml: &str) -> Result<ComposeFile, String> {
	let mut file = parse_str(yaml).map_err(|error| error.to_string())?;
	normalize_default_network(&mut file);
	crate::compose::resolve::validate::validate(&file).map_err(|error| error.to_string())?;
	Ok(file)
}

#[test]
fn a_tagged_service_entry_with_a_null_declaration_is_refused() {
	let error = load_error("services:\n  app: !override {image: x, x-podup-ingress: null}\n");
	assert!(
		error.contains("service 'app' x-podup-ingress: a null value declares nothing; remove the key or write the declaration"),
		"{error}"
	);
}

#[test]
fn a_tagged_init_step_with_a_null_declaration_is_refused() {
	let yaml = "services:\n  app:\n    image: x\n    pre_start:\n      - !override {image: y, x-podup-ingress: null}\n";
	let error = load_error(yaml);
	assert!(
		error.contains("service 'app/pre_start[1]' x-podup-ingress: is supported on services only"),
		"{error}"
	);
}

#[test]
fn a_reset_of_a_whole_service_entry_removes_it() {
	let file = parse_str(
		"services:\n  app: !reset {image: x, x-podup-ingress: null}\n  web:\n    image: y\n",
	)
	.expect("the file parses");
	assert!(!file.services.contains_key("app"));
	assert!(file.services.contains_key("web"));
}

#[test]
fn a_tagged_services_section_with_a_null_declaration_is_refused() {
	let error =
		load_error("services: !override\n  app:\n    image: x\n    x-podup-ingress: null\n");
	assert!(
		error.contains("service 'app' x-podup-ingress: a null value declares nothing; remove the key or write the declaration"),
		"{error}"
	);
}

#[test]
fn a_tagged_key_with_an_override_null_is_refused() {
	let error =
		load_error("services:\n  app:\n    image: x\n    x-podup-ingress: !override null\n");
	assert!(
		error.contains("service 'app' x-podup-ingress: a null value declares nothing; remove the key or write the declaration"),
		"{error}"
	);
}

#[test]
fn a_reset_of_the_key_is_removal_not_a_declaration() {
	let file = outcome("services:\n  app:\n    image: x\n    x-podup-ingress: !reset null\n")
		.expect("a reset of the key is accepted");
	assert!(file.services["app"].ingress.is_none());
}

#[test]
fn an_anchored_service_entry_with_a_null_declaration_is_refused_through_its_alias() {
	let error =
		load_error("services:\n  app: &a\n    image: x\n    x-podup-ingress: null\n  web: *a\n");
	assert!(
		error.contains("a null value declares nothing; remove the key or write the declaration"),
		"{error}"
	);
}

#[test]
fn an_anchored_services_section_with_a_null_declaration_is_refused() {
	let error =
		load_error("x-s: &s\n  app:\n    image: x\n    x-podup-ingress: null\nservices: *s\n");
	assert!(
		error.contains("service 'app' x-podup-ingress: a null value declares nothing; remove the key or write the declaration"),
		"{error}"
	);
}

#[test]
fn a_merge_key_at_the_service_level_brings_a_null_declaration() {
	let error =
		load_error("x-b: &b\n  image: x\n  x-podup-ingress: null\nservices:\n  app:\n    <<: *b\n");
	assert!(
		error.contains("service 'app' x-podup-ingress: a null value declares nothing; remove the key or write the declaration"),
		"{error}"
	);
}

#[test]
fn a_merge_key_at_the_services_level_brings_a_null_declaration() {
	let error = load_error(
		"x-all: &all\n  app:\n    image: x\n    x-podup-ingress: null\nservices:\n  <<: *all\n",
	);
	assert!(
		error.contains("service 'app' x-podup-ingress: a null value declares nothing; remove the key or write the declaration"),
		"{error}"
	);
}

#[test]
fn a_null_declaration_reached_through_extends_from_a_tagged_service_is_refused() {
	let dir = tempfile::tempdir().expect("a temporary directory");
	let paths = write_files(
		&dir,
		&[
			(
				"base.yaml",
				"services:\n  app: !override {image: x, x-podup-ingress: null}\n",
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
fn a_null_declaration_in_an_included_file_is_refused() {
	let dir = tempfile::tempdir().expect("a temporary directory");
	let paths = write_files(
		&dir,
		&[
			(
				"inc.yaml",
				"services:\n  app:\n    image: x\n    x-podup-ingress: null\n",
			),
			(
				"compose.yaml",
				"include:\n  - inc.yaml\nservices:\n  web:\n    image: y\n",
			),
		],
	);
	let error = files_error(&paths[1..]);
	assert!(
		error.contains("service 'app' x-podup-ingress: a null value declares nothing; remove the key or write the declaration"),
		"{error}"
	);
}

#[test]
fn a_key_written_twice_with_a_null_last_is_refused() {
	let yaml = "services:\n  app:\n    image: x\n    x-podup-ingress:\n      policy: ./p\n      port: 3000\n      publish: \"127.0.0.1:8080\"\n    x-podup-ingress:\n";
	let error = outcome(yaml).expect_err("a duplicate key must not load");
	assert!(error.contains("failed to parse compose file"), "{error}");
}

#[test]
fn a_key_written_twice_with_a_null_first_is_refused() {
	let yaml = "services:\n  app:\n    image: x\n    x-podup-ingress:\n    x-podup-ingress:\n      policy: ./p\n      port: 3000\n      publish: \"127.0.0.1:8080\"\n";
	let error = outcome(yaml).expect_err("a duplicate key must not load");
	assert!(error.contains("failed to parse compose file"), "{error}");
}

#[test]
fn an_override_null_over_a_real_base_declaration_is_refused() {
	let dir = tempfile::tempdir().expect("a temporary directory");
	let paths = write_files(
		&dir,
		&[
			("base.yaml", "services:\n  app:\n    image: x\n    x-podup-ingress:\n      policy: ./p\n      port: 3000\n      publish: \"127.0.0.1:8080\"\n"),
			("over.yaml", "services:\n  app:\n    x-podup-ingress:\n"),
		],
	);
	let error = files_error(&paths);
	assert!(
		error.contains("service 'app' x-podup-ingress: a null value declares nothing; remove the key or write the declaration"),
		"{error}"
	);
}

#[test]
fn a_tagged_override_entry_with_a_null_declaration_over_a_real_base_is_refused() {
	let dir = tempfile::tempdir().expect("a temporary directory");
	let paths = write_files(
		&dir,
		&[
			("base.yaml", "services:\n  app:\n    image: x\n    x-podup-ingress:\n      policy: ./p\n      port: 3000\n      publish: \"127.0.0.1:8080\"\n"),
			("over.yaml", "services:\n  app: !override {image: x, x-podup-ingress: null}\n"),
		],
	);
	let error = files_error(&paths);
	assert!(
		error.contains("service 'app' x-podup-ingress: a null value declares nothing; remove the key or write the declaration"),
		"{error}"
	);
}

#[test]
fn a_tagged_jobs_entry_with_a_null_declaration_is_refused() {
	let yaml = "services:\n  app:\n    image: x\njobs:\n  j: !override {image: y, triggers: {manual: true}, x-podup-ingress: null}\n";
	let error = load_error(yaml);
	assert!(
		error.contains("job 'j' x-podup-ingress: is supported on services only"),
		"{error}"
	);
}

#[test]
fn a_tagged_init_step_list_with_a_null_declaration_is_refused() {
	let yaml = "services:\n  app:\n    image: x\n    pre_start: !override\n      - image: y\n        x-podup-ingress: null\n";
	let error = load_error(yaml);
	assert!(
		error.contains("service 'app/pre_start[1]' x-podup-ingress: is supported on services only"),
		"{error}"
	);
}

#[test]
fn a_null_declaration_on_a_hardened_service_is_refused() {
	let yaml = "services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-profile: hardened\n    x-podup-ingress: null\nnetworks:\n  inside:\n    internal: true\n";
	let error = match outcome(yaml) {
		Err(error) => error,
		Ok(_) => panic!("the declaration must be refused"),
	};
	assert!(
		error.contains("service 'app' x-podup-ingress: a null value declares nothing; remove the key or write the declaration"),
		"{error}"
	);
}

#[test]
fn the_same_declaration_in_either_file_order_is_refused() {
	let dir = tempfile::tempdir().expect("a temporary directory");
	let paths = write_files(
		&dir,
		&[
			(
				"base.yaml",
				"services:\n  app:\n    image: x\n    x-podup-ingress: null\n",
			),
			("over.yaml", "services:\n  app:\n    labels:\n      a: b\n"),
		],
	);
	let error = files_error(&paths);
	assert!(
		error.contains("a null value declares nothing; remove the key or write the declaration"),
		"{error}"
	);
	let reversed = [paths[1].clone(), paths[0].clone()];
	let error = files_error(&reversed);
	assert!(
		error.contains("a null value declares nothing; remove the key or write the declaration"),
		"{error}"
	);
}

#[test]
fn a_tagged_jobs_section_with_a_null_declaration_is_refused() {
	let yaml = "services:\n  app:\n    image: x\njobs: !override\n  j:\n    image: y\n    triggers: {manual: true}\n    x-podup-ingress: null\n";
	let error = load_error(yaml);
	assert!(
		error.contains("job 'j' x-podup-ingress: is supported on services only"),
		"{error}"
	);
}

#[test]
fn an_anchored_init_step_with_a_null_declaration_is_refused_through_its_alias() {
	let yaml = "x-st: &st {image: y, x-podup-ingress: null}\nservices:\n  app:\n    image: x\n    pre_start:\n      - *st\n";
	let error = load_error(yaml);
	assert!(
		error.contains("service 'app/pre_start[1]' x-podup-ingress: is supported on services only"),
		"{error}"
	);
}

#[test]
fn a_merge_key_inside_an_init_step_brings_a_null_declaration() {
	let yaml = "x-b: &b {image: y, x-podup-ingress: null}\nservices:\n  app:\n    image: x\n    pre_start:\n      - <<: *b\n";
	let error = load_error(yaml);
	assert!(
		error.contains("service 'app/pre_start[1]' x-podup-ingress: is supported on services only"),
		"{error}"
	);
}

#[test]
fn a_whole_entry_override_without_the_key_replaces_the_base_declaration() {
	// Pinned as it is: `app: !override {...}` replaces the whole service, as the
	// merge defines it, so a base's filter is replaced with the service. The
	// operator wrote that replacement; the maintainer decides whether it should
	// be refused instead.
	let dir = tempfile::tempdir().expect("a temporary directory");
	let paths = write_files(
		&dir,
		&[
			("base.yaml", "services:\n  app:\n    image: x\n    x-podup-ingress:\n      policy: ./p\n      port: 3000\n      publish: \"127.0.0.1:8080\"\n"),
			("over.yaml", "services:\n  app: !override {image: z}\n"),
		],
	);
	let file = parse_files_with_project_in(&paths, &[], true, None, None)
		.expect("a whole-entry override is accepted as the merge defines it");
	assert!(file.services["app"].ingress.is_none());
}

#[test]
fn a_null_declaration_in_a_job_init_step_is_refused() {
	let yaml = "services:\n  app:\n    image: x\njobs:\n  j:\n    image: y\n    triggers: {manual: true}\n    pre_start:\n      - image: z\n        x-podup-ingress: null\n";
	let error = load_error(yaml);
	assert!(
		error.contains("job 'j/pre_start[1]' x-podup-ingress: is supported on services only"),
		"{error}"
	);
}

#[test]
fn a_null_declaration_in_the_second_init_step_names_that_step() {
	let yaml = "services:\n  app:\n    image: x\n    pre_start:\n      - image: y\n      - image: z\n        x-podup-ingress: null\n";
	let error = load_error(yaml);
	assert!(
		error.contains("service 'app/pre_start[2]' x-podup-ingress: is supported on services only"),
		"{error}"
	);
	assert!(!error.contains("pre_start[1]"), "{error}");
}

#[test]
fn a_service_null_declaration_survives_a_nested_reset_of_the_override() {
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
				"services:\n  app:\n    labels:\n      a: !reset null\n",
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
fn a_step_null_declaration_survives_a_nested_reset_of_the_override() {
	let dir = tempfile::tempdir().expect("a temporary directory");
	let paths = write_files(
		&dir,
		&[
			("base.yaml", "services:\n  app:\n    image: x\n    pre_start:\n      - image: y\n        x-podup-ingress: null\n"),
			("over.yaml", "services:\n  app:\n    labels:\n      a: !reset null\n"),
		],
	);
	let error = files_error(&paths);
	assert!(
		error.contains("service 'app/pre_start[1]' x-podup-ingress: is supported on services only"),
		"{error}"
	);
}

#[test]
fn a_null_declaration_reached_through_a_three_level_extends_chain_is_refused() {
	let dir = tempfile::tempdir().expect("a temporary directory");
	let paths = write_files(
		&dir,
		&[
			(
				"a.yaml",
				"services:\n  app:\n    image: x\n    x-podup-ingress: null\n",
			),
			(
				"b.yaml",
				"services:\n  mid:\n    extends:\n      file: a.yaml\n      service: app\n",
			),
			(
				"c.yaml",
				"services:\n  top:\n    extends:\n      file: b.yaml\n      service: mid\n",
			),
		],
	);
	let error = files_error(&paths[2..]);
	assert!(
		error.contains("service 'top' x-podup-ingress: a null value declares nothing; remove the key or write the declaration"),
		"{error}"
	);
}

#[test]
fn a_declaration_round_trips_through_serde_and_an_undeclared_service_has_no_key() {
	let file = parse_str("services:\n  app:\n    image: x\n    x-podup-ingress:\n      policy: ./p\n      port: 3000\n      publish: \"127.0.0.1:8080\"\n")
		.expect("the file parses");
	let service = &file.services["app"];
	let text = serde_yaml::to_string(service).expect("the service serializes");
	assert!(text.contains("x-podup-ingress:"), "{text}");
	assert!(
		text.contains("policy: ./p") && text.contains("port: 3000"),
		"{text}"
	);
	assert!(text.contains("publish: 127.0.0.1:8080"), "{text}");
	let back: crate::compose::types::Service = serde_yaml::from_str(&text).expect("it parses back");
	assert_eq!(back.ingress, service.ingress);
	let plain = parse_str("services:\n  app:\n    image: x\n").expect("the file parses");
	let text = serde_yaml::to_string(&plain.services["app"]).expect("the service serializes");
	assert!(!text.contains("x-podup-ingress"), "{text}");
}

#[test]
fn the_presence_flag_is_not_serialized() {
	let file = parse_str("services:\n  app:\n    image: x\n    x-podup-ingress: null\n")
		.expect("the file parses");
	assert!(file.services["app"].ingress_declared);
	let text = serde_yaml::to_string(&file.services["app"]).expect("the service serializes");
	assert!(!text.contains("ingress_declared"), "{text}");
}

#[test]
fn a_port_above_the_range_is_a_parse_error_and_not_truncated() {
	let error = parse_str("services:\n  app:\n    image: x\n    x-podup-ingress:\n      policy: ./p\n      port: 70000\n      publish: \"127.0.0.1:8080\"\n")
		.expect_err("the port is out of range")
		.to_string();
	assert!(
		error.contains(
			"service 'app' x-podup-ingress: port must be a number from 1 to 65535, for example port: 3000"
		),
		"{error}"
	);
}

#[test]
fn a_declaration_without_publish_is_a_parse_error() {
	let error = parse_str("services:\n  app:\n    image: x\n    x-podup-ingress:\n      policy: ./p\n      port: 3000\n")
		.expect_err("publish is required")
		.to_string();
	assert!(error.contains("failed to parse compose file"), "{error}");
}

/// The project of [`plain`] (`app` publishes `127.0.0.1:8080`) with `extra` added.
fn with(extra: &str) -> String {
	format!("{}{extra}", plain())
}

#[test]
fn a_bracketed_ipv6_host_ip_of_a_ports_entry_is_compared() {
	let yaml = 	"services:\n  app:\n    image: x\n    x-podup-ingress:\n      policy: ./i.policy\n      port: 3000\n      publish: \"[::1]:8080\"\n  web:\n    image: y\n    ports: [\"[::1]:8080:80\"]\n";
	let error = error_of(yaml);
	assert!(
		error.contains("service 'web' ports: host port 8080 is already used by service 'app' x-podup-ingress: publish [::1]:8080"),
		"{error}"
	);
}

#[test]
fn an_exact_ipv4_host_ip_of_a_ports_entry_is_compared() {
	let error = error_of(&with(
		"  web:\n    image: y\n    ports: [\"127.0.0.1:8080:80\"]\n",
	));
	assert!(
		error.contains("service 'web' ports: host port 8080 is already used by service 'app' x-podup-ingress: publish 127.0.0.1:8080"),
		"{error}"
	);
}

#[test]
fn a_job_port_on_a_published_address_is_refused() {
	let yaml = with("jobs:\n  j:\n    image: y\n    triggers: {manual: true}\n    ports: [\"127.0.0.1:8080:80\"]\n");
	let error = error_of(&yaml);
	assert!(
		error.contains("job 'j' ports: host port 8080 is already used by service 'app' x-podup-ingress: publish 127.0.0.1:8080"),
		"{error}"
	);
}

#[test]
fn an_init_step_port_on_a_published_address_is_refused() {
	let yaml = with("  web:\n    image: y\n    pre_start:\n      - image: z\n        ports: [\"127.0.0.1:8080:80\"]\n");
	let error = error_of(&yaml);
	assert!(
		error.contains("service 'web/pre_start[1]' ports: host port 8080 is already used by service 'app' x-podup-ingress: publish 127.0.0.1:8080"),
		"{error}"
	);
}

#[test]
fn a_udp_port_on_a_tcp_publish_is_not_a_clash() {
	accepts(&with(
		"  web:\n    image: y\n    ports: [\"127.0.0.1:8080:80/udp\"]\n",
	));
}

#[test]
fn a_host_port_of_zero_is_not_compared() {
	accepts(&with("  web:\n    image: y\n    ports: [\"0:80\"]\n"));
}

#[test]
fn a_host_name_as_host_ip_is_not_compared() {
	// Pinned as it is: a host name is not an address, so the entry is left to the
	// engine and the ingress check accepts the file.
	let mut file = parse_str(&with(
		"  web:\n    image: y\n    ports: [\"localhost:8080:80\"]\n",
	))
	.expect("the file parses");
	normalize_default_network(&mut file);
	super::validate(&file).expect("a host name is not compared, so the file is accepted");
}
