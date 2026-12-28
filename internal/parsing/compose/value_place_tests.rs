//! The place of a value the typed model refuses: the path of the key, the kind
//! that was expected, and the file, without the value itself.

use super::{parse_files_with_env_files, parse_str};

/// The message of a document that does not parse.
fn refusal(yaml: &str) -> String {
	parse_str(yaml)
		.expect_err("the document must be refused")
		.to_string()
}

#[test]
fn each_kind_of_mismatch_names_its_key_path_and_the_kind_expected() {
	let cases = [
		// A mapping where a list is expected, at a service key.
		(
			"services:\n  web:\n    image: nginx\n    ports:\n      too: many\n",
			"services.web.ports at line 4, column 5: expected a list",
		),
		// A list where text is expected, at a service key.
		(
			"services:\n  web:\n    image: [a]\n",
			"services.web.image at line 3, column 5: expected text",
		),
		// Text where true or false is expected, at a service key.
		(
			"services:\n  web:\n    image: nginx\n    privileged: maybe\n",
			"services.web.privileged at line 4, column 5: expected true or false",
		),
		// A nested key.
		(
			"services:\n  web:\n    image: nginx\n    logging:\n      driver: [a]\n",
			"services.web.logging.driver at line 5, column 7: expected text",
		),
		// A list item.
		(
			"services:\n  web:\n    image: nginx\n    cap_add:\n      - [a]\n",
			"services.web.cap_add[0] at line 5, column 9: expected text",
		),
		// A top-level key, and a top-level key of another kind.
		(
			"name: [a]\nservices:\n  web:\n    image: nginx\n",
			"name at line 1, column 1: expected text",
		),
		(
			"services:\n  web:\n    image: nginx\nvolumes: [x]\n",
			"volumes at line 4, column 1: expected a mapping",
		),
		// An unknown key inside the ingress block names the key.
		(
			"services:\n  web:\n    image: nginx\n    x-podup-ingress:\n      policy: 5\n      port: 3000\n      publish: \"127.0.0.1:3000\"\n",
			"services.web.x-podup-ingress.policy at line 5, column 7: expected text",
		),
	];
	for (yaml, expected) in cases {
		let message = refusal(yaml);
		assert!(
			message.ends_with(expected),
			"expected {expected:?} in {message:?}"
		);
		assert!(
			message.starts_with("failed to parse compose file: "),
			"{message:?}"
		);
	}
}

#[test]
fn a_wrong_value_that_looks_like_a_secret_is_not_in_the_message_or_the_debug_form() {
	let error = parse_str("services:\n  web:\n    image: nginx\n    ports: s3cr3t-token\n")
		.expect_err("the document must be refused");
	let message = error.to_string();
	assert!(
		message.ends_with("services.web.ports at line 4, column 5: expected a list"),
		"{message}"
	);
	assert!(!message.contains("s3cr3t-token"), "{message}");
	let debug = format!("{error:?}");
	assert!(!debug.contains("s3cr3t-token"), "{debug}");
}

#[test]
fn a_service_name_with_a_newline_or_a_bidi_character_is_escaped() {
	let newline = refusal("services:\n  \"we\\nb\":\n    image: nginx\n    ports: 5\n");
	assert!(!newline.contains('\n'), "{newline:?}");
	assert!(
		newline.ends_with(".ports at line 4, column 5: expected a list"),
		"{newline}"
	);

	let bidi = refusal("services:\n  \"we\\u202eb\":\n    image: nginx\n    ports: 5\n");
	assert!(!bidi.contains('\u{202e}'), "{bidi:?}");
	assert!(
		bidi.contains("services.we\\u{202e}b.ports at line 4, column 5: expected a list"),
		"{bidi}"
	);
}

#[test]
fn several_files_name_the_one_where_the_value_is() {
	let dir = tempfile::tempdir().unwrap();
	let first = dir.path().join("first.yaml");
	let second = dir.path().join("second.yaml");
	std::fs::write(&first, "services:\n  web:\n    image: nginx\n").unwrap();
	std::fs::write(
		&second,
		"services:\n  web:\n    image: nginx\n    ports:\n      too: many\n",
	)
	.unwrap();
	let message = parse_files_with_env_files(&[first, second], &[])
		.expect_err("the second file must be refused")
		.to_string();
	assert!(
		message.ends_with("second.yaml: services.web.ports at line 4, column 5: expected a list"),
		"{message}"
	);
	assert!(!message.contains("first.yaml"), "{message}");
}
