//! Values read and values skipped, for the inputs that the golden file of the
//! library in use covers. Each line is checked against the text recorded here
//! and against the library in use, read live.

use serde::de::IgnoredAny;

use crate::de::{ignored_from_str, value_with};
use crate::limits::Limits;
use crate::policy::Shipped;

/// The place of an error, as `(line, column)`, then its message.
fn render(place: Option<(usize, usize)>, message: String) -> String {
	match place {
		Some((line, column)) => format!("({line},{column}) {message}"),
		None => message,
	}
}

/// The first document read as a value by the reader.
fn ours_value(input: &str) -> String {
	match value_with::<Shipped>(input, Limits::default()) {
		Ok(value) => format!("ok {value:?}"),
		Err(error) => render(
			error.location().map(|at| (at.line(), at.column())),
			error.to_string(),
		),
	}
}

/// The first document skipped by the reader.
fn ours_skipped(input: &str) -> String {
	match ignored_from_str(input, Limits::default()) {
		Ok(()) => "ok".to_owned(),
		Err(error) => render(
			error.location().map(|at| (at.line(), at.column())),
			error.to_string(),
		),
	}
}

/// The first document read as a value by the library in use.
fn old_value(input: &str) -> String {
	match yaml_serde::from_str::<yaml_serde::Value>(input) {
		Ok(value) => format!("ok {value:?}"),
		Err(error) => render(
			error.location().map(|at| (at.line(), at.column())),
			error.to_string(),
		),
	}
}

/// The first document skipped by the library in use.
fn old_skipped(input: &str) -> String {
	match yaml_serde::from_str::<IgnoredAny>(input) {
		Ok(_) => "ok".to_owned(),
		Err(error) => render(
			error.location().map(|at| (at.line(), at.column())),
			error.to_string(),
		),
	}
}

/// The message of the reader for a skipped document, without its place.
fn skipped_message(input: &str) -> String {
	match ignored_from_str(input, Limits::default()) {
		Ok(()) => "ok".to_owned(),
		Err(error) => error.to_string(),
	}
}

/// The message of the library in use for a skipped document, without its place.
fn old_skipped_message(input: &str) -> String {
	match yaml_serde::from_str::<IgnoredAny>(input) {
		Ok(_) => "ok".to_owned(),
		Err(error) => error.to_string(),
	}
}

/// A nesting of 200 brackets, past the depth ceiling of 128.
fn deep() -> String {
	format!("{}{}", "[".repeat(200), "]".repeat(200))
}

/// One line of the golden comparison: its name, its input, the text of the
/// value and the text of the skipped form.
struct Golden {
	name: &'static str,
	input: String,
	value: &'static str,
	skipped: &'static str,
}

fn golden() -> Vec<Golden> {
	vec![
		Golden {
			name: "deep_field",
			input: format!("known: x\nother: {}\n", deep()),
			value: "(2,135) recursion limit exceeded at line 2 column 135",
			skipped: "ok",
		},
		Golden {
			name: "recursive_alias_field",
			input: "known: x\nother: &a [*a]\n".to_owned(),
			value: "(2,8) recursion limit exceeded at line 2 column 8",
			skipped: "ok",
		},
		Golden {
			name: "recursive_alias_root",
			input: "&a [*a]\n".to_owned(),
			value: "(1,1) recursion limit exceeded",
			skipped: "ok",
		},
		Golden {
			name: "duplicate_before_depth",
			input: "a: 1\na: 2\nb: {deep}\n".replace("{deep}", &deep()),
			value: "(1,1) duplicate entry with key \"a\"",
			skipped: "ok",
		},
		Golden {
			name: "depth_before_duplicate",
			input: format!("b: {}\na: 1\na: 2\n", deep()),
			value: "(1,131) recursion limit exceeded at line 1 column 131",
			skipped: "ok",
		},
		Golden {
			name: "duplicate_in_field",
			input: "known: x\nother: {a: 1, a: 2}\n".to_owned(),
			value: "(2,8) other: duplicate entry with key \"a\" at line 2 column 8",
			skipped: "ok",
		},
		Golden {
			name: "unknown_alias_field",
			input: "known: x\nother: *nope\n".to_owned(),
			value: "(2,8) unknown anchor at line 2 column 8",
			skipped: "(2,8) unknown anchor at line 2 column 8",
		},
		Golden {
			name: "big_integer_field",
			input: "known: x\nother: 18446744073709551616\n".to_owned(),
			value: "(2,8) other: invalid type: integer `18446744073709551616` as u128, expected any YAML value at line 2 column 8",
			skipped: "ok",
		},
	]
}

#[test]
fn golden_lines_read_as_recorded_and_as_the_old_library_does() {
	for line in golden() {
		let value = ours_value(&line.input);
		assert_eq!(value, line.value, "{} value", line.name);
		assert_eq!(value, old_value(&line.input), "{} value, old", line.name);
		let skipped = ours_skipped(&line.input);
		assert_eq!(skipped, line.skipped, "{} skipped", line.name);
		assert_eq!(
			skipped,
			old_skipped(&line.input),
			"{} skipped, old",
			line.name
		);
	}
}

#[test]
fn golden_keys_of_the_skipped_form_match_the_old_library() {
	// A simple key holds 1,024 bytes. The text after the key is at column 1,026
	// for a key of 1,025 bytes, and at column 514 for 513 characters of two bytes.
	let cases = [
		("x".repeat(1024), "ok"),
		(
			"x".repeat(1025),
			"mapping values are not allowed in this context at line 1 column 1026",
		),
		("\u{e9}".repeat(512), "ok"),
		(
			"\u{e9}".repeat(513),
			"mapping values are not allowed in this context at line 1 column 514",
		),
	];
	for (key, recorded) in cases {
		let input = format!("{key}: x\n");
		let skipped = skipped_message(&input);
		assert_eq!(skipped, recorded, "key of {} bytes", key.len());
		assert_eq!(
			skipped,
			old_skipped_message(&input),
			"key of {} bytes, old",
			key.len()
		);
	}
}
