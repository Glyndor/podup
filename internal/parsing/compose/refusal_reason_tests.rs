//! A refused document reaches the user with the reason of the refusal after
//! its place, for a file on disk and for stdin, and the reason never quotes a
//! value or a key of the document.

use std::path::Path;

use super::parse_file_with_env_files;
use super::parsing::parse_file_with_env_files_interp_with_stdin;

const BOM: &str = "\u{feff}";
const BOM_AFTER_START: &str = "a byte order mark is only allowed at the start of the file";

fn refused_file(bytes: &[u8]) -> String {
	let dir = tempfile::tempdir().unwrap();
	let path = dir.path().join("compose.yaml");
	std::fs::write(&path, bytes).unwrap();
	match parse_file_with_env_files(&path, &[]) {
		Ok(_) => panic!("the document is accepted"),
		Err(error) => error.to_string(),
	}
}

fn refused_stdin(text: &str) -> String {
	match parse_file_with_env_files_interp_with_stdin(Path::new("-"), &[], true, Some(text), None) {
		Ok(_) => panic!("the document is accepted"),
		Err(error) => error.to_string(),
	}
}

#[test]
fn a_second_byte_order_mark_at_the_start_is_refused_from_a_file() {
	let error = refused_file(format!("{BOM}{BOM}name: t\nservices: {{}}\n").as_bytes());
	assert!(error.contains("at line 1, column 1"), "{error}");
	assert!(error.ends_with(&format!(": {BOM_AFTER_START}")), "{error}");
	assert!(!error.contains("unknown top-level key"), "{error}");
}

#[test]
fn a_second_byte_order_mark_at_the_start_is_refused_from_stdin() {
	let error = refused_stdin(&format!("{BOM}{BOM}name: t\nservices: {{}}\n"));
	assert!(error.contains("at line 1, column 1"), "{error}");
	assert!(error.ends_with(&format!(": {BOM_AFTER_START}")), "{error}");
}

#[test]
fn a_single_byte_order_mark_at_the_start_is_accepted_from_a_file() {
	let dir = tempfile::tempdir().unwrap();
	let path = dir.path().join("compose.yaml");
	std::fs::write(&path, format!("{BOM}name: t\nservices: {{}}\n")).unwrap();
	let file = parse_file_with_env_files(&path, &[]).expect("one mark is accepted");
	assert_eq!(file.name.as_deref(), Some("t"));
}

#[test]
fn a_byte_order_mark_after_a_comment_is_refused_with_its_reason_from_a_file() {
	let error = refused_file(format!("name: t\n\n# c\n{BOM}services: {{}}\n").as_bytes());
	assert!(error.contains("at line 4, column 1"), "{error}");
	assert!(error.ends_with(&format!(": {BOM_AFTER_START}")), "{error}");
}

#[test]
fn a_tab_in_indentation_is_refused_with_its_reason_and_no_key_value() {
	let error = refused_file(b"services:\n\tSECRETKEY:\n    image: nginx\n");
	assert!(error.contains("at line 2, column 1"), "{error}");
	assert!(
		error.ends_with(": found character that cannot start any token"),
		"{error}"
	);
	assert!(!error.contains("SECRETKEY"), "{error}");
}

#[test]
fn an_unknown_escape_is_refused_with_its_reason_and_no_value() {
	let error = refused_file(b"name: \"SECRETVALUE\\q\"\nservices: {}\n");
	assert!(error.contains("at line 1, column"), "{error}");
	assert!(
		error.ends_with(": found unknown escape character"),
		"{error}"
	);
	assert!(!error.contains("SECRETVALUE"), "{error}");
}

#[test]
fn an_unclosed_quote_is_refused_with_its_reason_and_no_value() {
	let error = refused_file(b"name: \"SECRETVALUE\nservices: {}\n");
	assert!(error.contains("at line"), "{error}");
	assert!(
		error.ends_with(": found unexpected end of stream"),
		"{error}"
	);
	assert!(!error.contains("SECRETVALUE"), "{error}");
}

#[test]
fn a_control_character_is_refused_with_its_reason_and_no_value() {
	let error = refused_file(b"name: SECRETVALUE\x01\nservices: {}\n");
	assert!(error.contains("at line 1, column"), "{error}");
	assert!(
		error.ends_with(": control characters are not allowed"),
		"{error}"
	);
	assert!(!error.contains("SECRETVALUE"), "{error}");
}

#[test]
fn a_byte_order_mark_after_a_crlf_line_break_is_refused_with_its_reason_from_a_file() {
	let error = refused_file(format!("name: t\r\n{BOM}services: {{}}\r\n").as_bytes());
	assert!(error.contains("at line 2, column 1"), "{error}");
	assert!(error.ends_with(&format!(": {BOM_AFTER_START}")), "{error}");
}
