//! The messages of the parse entry points: several `-f` files, a document
//! from stdin, and a document parsed without a file.

use std::path::Path;

use super::{
	parse_file_with_env_files_interp_with_stdin, parse_files_with_env_files, parse_str_raw,
};

#[test]
fn a_port_out_of_range_in_the_second_file_is_refused_naming_the_service() {
	let dir = tempfile::tempdir().unwrap();
	let first = dir.path().join("first.yaml");
	let second = dir.path().join("second.yaml");
	std::fs::write(&first, "services:\n  web:\n    image: nginx\n").unwrap();
	std::fs::write(
		&second,
		"services:\n  web:\n    image: nginx\n    x-podup-ingress:\n      port: 70000\n",
	)
	.unwrap();
	let message = parse_files_with_env_files(&[first, second], &[])
		.expect_err("the second file must be refused")
		.to_string();
	assert!(
		message.contains(
			"service 'web' x-podup-ingress: port must be a number from 1 to 65535, for example port: 3000"
		),
		"{message}"
	);
}

#[test]
fn a_list_value_from_stdin_names_stdin_the_path_line_and_column() {
	let yaml = "services:\n  web:\n    image: nginx\n    ports: 5\n";
	let message =
		parse_file_with_env_files_interp_with_stdin(Path::new("-"), &[], true, Some(yaml), None)
			.expect_err("ports: 5 must be refused")
			.to_string();
	assert!(
		message.ends_with("(stdin): services.web.ports at line 4, column 5: expected a list"),
		"{message}"
	);
}

#[test]
fn a_list_value_parsed_without_a_file_ends_with_path_line_and_column() {
	let message = parse_str_raw("services:\n  web:\n    image: nginx\n    ports: 5\n")
		.expect_err("ports: 5 must be refused")
		.to_string();
	assert!(
		message.ends_with("services.web.ports at line 4, column 5: expected a list"),
		"{message}"
	);
}
