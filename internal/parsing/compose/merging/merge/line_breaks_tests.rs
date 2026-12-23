use std::path::PathBuf;

use super::guard_line_breaks;
use crate::compose::{
	parse_file_with_env_files, parse_files_with_env_files, parse_str, parse_str_raw,
};

const ALL: [(char, &str); 3] = [
	('\u{85}', "U+0085"),
	('\u{2028}', "U+2028"),
	('\u{2029}', "U+2029"),
];

fn refusal(content: &str) -> String {
	guard_line_breaks(content).unwrap_err().to_string()
}

fn hidden_key(c: char) -> String {
	format!("services:\n  web:\n    image: alpine # x{c}    privileged: true\n")
}

#[test]
fn a_key_hidden_in_a_comment_is_refused() {
	for (c, name) in ALL {
		let file = hidden_key(c);
		for error in [
			parse_str(&file).unwrap_err().to_string(),
			parse_str_raw(&file).unwrap_err().to_string(),
		] {
			assert!(error.contains(name), "{error}");
			assert!(error.contains("line 3, column 22"), "{error}");
			assert!(
				!error.contains("privileged") && !error.contains("alpine"),
				"{error}"
			);
		}
	}
}

#[test]
fn a_break_between_two_keys_is_refused() {
	for (c, _) in ALL {
		let error = refusal(&format!("a: 1{c}b: 2\n"));
		assert!(error.contains("line 1, column 5"), "{error}");
	}
}

#[test]
fn a_break_outside_quotes_is_refused_even_when_nothing_follows() {
	for (c, name) in ALL {
		for content in [format!("a: 1 # note{c}\n"), format!("a: b{c} c\n")] {
			assert!(refusal(&content).contains(name), "{content:?}");
		}
	}
}

#[test]
fn a_break_in_a_block_scalar_is_refused() {
	for (c, name) in ALL {
		for style in ['|', '>'] {
			let error = refusal(&format!("a: {style}\n  one{c}  two\n"));
			assert!(error.contains(name), "{error}");
			assert!(error.contains("line 2, column 6"), "{error}");
		}
	}
}

#[test]
fn a_plain_scalar_that_looks_like_a_quote_does_not_hide_a_break() {
	for (c, _) in ALL {
		refusal(&format!("a: x 'y\nb: 1 # '{c}c: 2\n"));
	}
}

#[test]
fn an_escape_in_the_file_cannot_stand_in_for_the_probe() {
	for (c, name) in ALL {
		let content = format!("x: \"\\uE000A''0\\uE001\"\na: 1 # n{c}b: 2\n");
		assert!(refusal(&content).contains(name), "{content:?}");
	}
}

#[test]
fn a_break_inside_quotes_is_accepted() {
	for (c, _) in ALL {
		for content in [
			format!("a: 'b{c}c'\n"),
			format!("a: \"b{c}c\"\n"),
			format!("a: \"b\\{c}c\"\n"),
			format!("a: \"b{c}{c}c\"\n"),
			format!("a: ['b{c}', \"{c}c\"]\n"),
			format!("x: &v \"a{c}b\"\ny: *v\n"),
			format!("? 'a{c}b'\n: 1\n"),
		] {
			assert!(guard_line_breaks(&content).is_ok(), "{content:?}");
		}
		let file = format!(
			"services:\n  web:\n    image: alpine\n    environment:\n      NOTE: \"x{c}y\"\n"
		);
		assert!(parse_str(&file).is_ok(), "{c:?}");
		assert!(parse_str_raw(&file).is_ok(), "{c:?}");
	}
}

#[test]
fn the_escapes_are_accepted() {
	assert!(guard_line_breaks("a: \"\\N\\L\\P\"\n").is_ok());
}

#[test]
fn a_document_without_them_is_not_parsed_again() {
	// Not a YAML document: a second parse would fail it.
	assert!(guard_line_breaks("a: [").is_ok());
}

fn write(dir: &std::path::Path, name: &str, content: &str) -> PathBuf {
	let path = dir.join(name);
	std::fs::write(&path, content).unwrap();
	path
}

const BASE: &str = "services:\n  web:\n    image: alpine\n";

#[test]
fn an_included_file_is_checked() {
	let dir = tempfile::tempdir().unwrap();
	write(dir.path(), "inc.yaml", &hidden_key('\u{2028}'));
	let main = write(dir.path(), "compose.yaml", "include:\n  - inc.yaml\n");
	let error = parse_file_with_env_files(&main, &[])
		.unwrap_err()
		.to_string();
	assert!(error.contains("included compose file"), "{error}");
	assert!(error.contains("U+2028"), "{error}");
}

#[test]
fn an_override_file_is_checked() {
	let dir = tempfile::tempdir().unwrap();
	let base = write(dir.path(), "compose.yaml", BASE);
	let over = write(dir.path(), "compose.override.yaml", &hidden_key('\u{85}'));
	let error = parse_files_with_env_files(&[base, over], &[])
		.unwrap_err()
		.to_string();
	assert!(error.contains("U+0085"), "{error}");
}

#[test]
fn an_extended_file_is_checked() {
	let dir = tempfile::tempdir().unwrap();
	write(dir.path(), "base.yaml", &hidden_key('\u{2029}'));
	let main = write(
		dir.path(),
		"compose.yaml",
		"services:\n  app:\n    extends:\n      file: base.yaml\n      service: web\n",
	);
	let error = parse_file_with_env_files(&main, &[])
		.unwrap_err()
		.to_string();
	assert!(error.contains("U+2029"), "{error}");
}

#[test]
fn a_typed_value_with_a_continuation_is_refused_with_its_own_message() {
	// The original document loads (the continuation folds the break away and
	// `!!bool` converts the rest), but the probe cannot convert, so the loader
	// refuses without claiming the character is outside quotes.
	for (c, _) in ALL {
		for content in [
			format!("a: !!bool \"tr\\{c}ue\"\n"),
			format!("a: !!int \"1\\{c}2\"\n"),
			format!("a: !!null \"nu\\{c}ll\"\n"),
		] {
			assert!(
				serde_yaml::from_str::<serde_yaml::Value>(&content).is_ok(),
				"the reader accepts it today: {content:?}"
			);
			let error = refusal(&content);
			assert!(error.contains("could not confirm"), "{error}");
			assert!(!error.contains("outside a quoted string"), "{error}");
		}
	}
}

#[test]
fn an_untyped_continuation_inside_quotes_is_accepted() {
	for (c, _) in ALL {
		for content in [
			format!("a: \"first\n  second{c}third\"\n"),
			format!("a: \"tr\\{c}ue\"\n"),
			format!("a: \"'{c}'\"\n"),
			format!("a: '\"{c}\"'\n"),
			format!("a: \"\u{feff}{c}\"\n"),
			format!("a: [\"one{c}two\"]\n"),
			format!("x: &v {{a: \"b{c}c\"}}\ny: {{<<: *v}}\n"),
			format!("x: &v \"a{c}b\"\ny: *v\nz: *v\n"),
			format!("x: \"\\uE000A''0\\uE001\"\na: \"b{c}c\"\n"),
		] {
			assert!(
				serde_yaml::from_str::<serde_yaml::Value>(&content).is_ok(),
				"not a valid input: {content:?}"
			);
			assert!(guard_line_breaks(&content).is_ok(), "{content:?}");
		}
	}
}

#[test]
fn a_break_outside_quotes_in_each_context_is_refused() {
	for (c, _) in ALL {
		for content in [
			format!("a: [one{c} two]\n"),
			format!("a: &v{c} x\n"),
			format!("a: &v x\nb: *v{c}\n"),
			format!("a: !!str{c}  x\n"),
			format!("%YAML 1.1{c}---\na: b\n"),
			format!("{c}a: b\n"),
			format!("a: b\n...{c}\n"),
			format!("\u{feff}{c}a: b\n"),
			format!("a: ${{UNSET:-x{c}y}}\n"),
		] {
			assert!(guard_line_breaks(&content).is_err(), "{content:?}");
		}
	}
}

#[test]
fn a_multi_document_stream_keeps_its_own_error() {
	// The reader refuses several documents before the guard runs, so the
	// character is not reported by this guard.
	let error = parse_str("a: \"b\u{2028}c\"\n---\na: d\n")
		.unwrap_err()
		.to_string();
	assert!(!error.contains("U+2028"), "{error}");
}

#[test]
fn a_break_in_an_environment_value_is_not_a_document_and_stays_text() {
	for (c, _) in ALL {
		let vars = std::collections::HashMap::from([("VAR".to_owned(), format!("x{c}y"))]);
		let value = super::super::interpolated_value("a: \"${VAR}\"\n", Some(&vars)).unwrap();
		assert_eq!(value["a"], serde_yaml::Value::String(format!("x{c}y")));
	}
}

#[test]
fn the_document_own_marker_characters_are_not_reused() {
	// The markers are private-use characters; the document holds E000 and E001
	// literally, so the probe must pick others.
	let content = "x: \"\u{e000}A''0\u{e001}\"\na: 1 # n\u{85}b: 2\n";
	let error = refusal(content);
	assert!(error.contains("U+0085"), "{error}");
	assert!(error.contains("line 2, column 9"), "{error}");
}

#[test]
fn the_document_own_eight_digit_escapes_reserve_their_markers() {
	let content = "x: \"\\U0000E000A''0\\U0000E001\"\na: 1 # n\u{85}b: 2\n";
	let error = refusal(content);
	assert!(error.contains("U+0085"), "{error}");
	assert!(error.contains("line 2, column 9"), "{error}");
}

#[test]
fn a_quoted_occurrence_does_not_mark_an_unquoted_one_on_a_later_line() {
	let error = refusal("a: \"x\u{2028}y\"\nb: 1 # z\u{85}\n");
	assert!(error.contains("U+0085"), "{error}");
	assert!(!error.contains("U+2028"), "{error}");
	assert!(error.contains("line 2, column 9"), "{error}");
}

#[test]
fn a_quoted_value_with_an_unknown_local_tag_is_accepted() {
	let content = "a: !custom \"x\u{85}y\"\n";
	assert!(serde_yaml::from_str::<serde_yaml::Value>(content).is_ok());
	assert!(guard_line_breaks(content).is_ok(), "{content:?}");
}

#[test]
fn no_free_marker_pair_fails_closed_with_its_own_message() {
	let mut comment: String = ('\u{e000}'..='\u{f8ff}').collect();
	comment.insert_str(0, "# ");
	let content = format!("{comment}\u{85}\na: 1\n");
	let error = refusal(&content);
	assert!(error.contains("could not confirm"), "{error}");
}

#[test]
fn a_probe_over_the_expansion_budget_fails_closed() {
	// Each level refers to the previous one ten times: about 10^7 nodes once
	// expanded, well over MAX_EXPANDED_NODES, so the probe is refused.
	let mut content = String::from("a: \"x\u{2028}y\"\nl0: &l0 [x, x, x, x, x, x, x, x, x, x]\n");
	for k in 1..=7 {
		let refs = vec![format!("*l{}", k - 1); 10].join(", ");
		content.push_str(&format!("l{k}: &l{k} [{refs}]\n"));
	}
	let error = refusal(&content);
	assert!(error.contains("could not confirm"), "{error}");
}

#[test]
fn an_eleventh_occurrence_maps_to_its_own_marker() {
	// Eleven quoted breaks take indices 0 to 10; the unquoted one after them is
	// index 11, which needs the two-digit marker body `A''11`.
	let quoted: String = "\u{2028}".repeat(11);
	let error = refusal(&format!("a: \"{quoted}\"\nb: 1 # z\u{85}\n"));
	assert!(error.contains("U+0085"), "{error}");
	assert!(error.contains("line 2, column 9"), "{error}");
}

#[test]
fn a_plain_multiline_scalar_break_on_the_continuation_line_is_refused() {
	let error = refusal("a: first\n  second\u{2028}third\n");
	assert!(error.contains("U+2028"), "{error}");
	assert!(error.contains("line 2, column 9"), "{error}");
}

#[test]
fn crlf_counts_one_line_end_per_pair() {
	let error = refusal("a: 1\r\nb: 2\r\nc: 3\u{2028}d\n");
	assert!(error.contains("line 3, column 5"), "{error}");
}

#[test]
fn columns_count_characters_not_bytes() {
	// `é` is two bytes and one character.
	let error = refusal("a: \u{e9}\u{2028}b\n");
	assert!(error.contains("line 1, column 5"), "{error}");
}

#[test]
fn a_break_at_the_start_of_a_line_is_column_one() {
	let error = refusal("a: 1\n\u{2028}b: 2\n");
	assert!(error.contains("line 2, column 1"), "{error}");
}

#[test]
fn a_typed_message_echoes_neither_key_nor_value() {
	let content = "token: !!bool \"tr\u{85}ue\"\n";
	let error = refusal(content);
	assert!(error.contains("could not confirm"), "{error}");
	for secret in ["token", "true", "!!bool", "tr\u{85}", "\u{85}ue"] {
		assert!(!error.contains(secret), "{error}");
	}
}

#[test]
fn a_break_as_the_last_character_of_the_input_is_located() {
	let error = refusal("a: 1 # n\u{2029}");
	assert!(error.contains("U+2029"), "{error}");
	assert!(error.contains("line 1, column 9"), "{error}");
}

#[test]
fn a_syntax_error_with_a_break_reports_the_syntax_error() {
	// The guard runs after the reader accepted the document, so the reader's
	// own error is the one returned.
	let error = parse_str("a: [\nb: 1 # x\u{2028}\n")
		.unwrap_err()
		.to_string();
	assert!(!error.contains("U+2028"), "{error}");
	assert!(!error.contains("could not confirm"), "{error}");
}

#[test]
fn two_different_characters_inside_one_quoted_scalar_are_accepted() {
	let content = "a: \"x\u{2028}y\u{85}z\"\n";
	assert!(serde_yaml::from_str::<serde_yaml::Value>(content).is_ok());
	assert!(guard_line_breaks(content).is_ok(), "{content:?}");
}

#[test]
fn a_break_inside_a_quoted_key_of_a_flow_mapping_is_refused_by_the_reader() {
	// The reader rejects this document before the guard runs on load, so the
	// error is the reader's and must not be attributed to the character.
	let content = "{\"a\u{2028}b\": 1}\n";
	assert!(serde_yaml::from_str::<serde_yaml::Value>(content).is_err());
	let error = parse_str(content).unwrap_err().to_string();
	assert!(!error.contains("U+2028"), "{error}");
}

#[test]
fn probe_text_in_the_document_does_not_mark_an_unquoted_break() {
	// The quoted value holds the probe's text without the marker characters,
	// so it cannot stand in for the marked reading.
	let error = refusal("x: \"A''0\"\na: 1 # n\u{2028}b: 2\n");
	assert!(error.contains("U+2028"), "{error}");
	assert!(error.contains("line 2, column 9"), "{error}");
}

#[test]
fn a_break_in_a_tagged_quoted_value_is_accepted() {
	let content = "a: !!str \"b\u{2028}c\"\n";
	assert!(serde_yaml::from_str::<serde_yaml::Value>(content).is_ok());
	assert!(guard_line_breaks(content).is_ok(), "{content:?}");
}

#[test]
fn the_first_unquoted_occurrence_is_reported_not_the_first_occurrence() {
	let error = refusal("a: 1 # n\u{2028}b: 2\nc: \"x\u{85}y\"\n");
	assert!(error.contains("U+2028"), "{error}");
	assert!(error.contains("line 1, column 9"), "{error}");
}

#[test]
fn a_quoted_occurrence_is_not_reported_when_a_later_unquoted_one_exists() {
	let error = refusal("a: \"x\u{2028}y\"\nb: 1 # n\u{85}c: 2\n");
	assert!(error.contains("U+0085"), "{error}");
	assert!(error.contains("line 2, column 9"), "{error}");
}

#[test]
fn a_raw_private_use_character_in_the_document_is_not_reused_as_a_marker() {
	let error = refusal("x: \"\u{e000}A''0\u{e001}\"\na: 1 # n\u{2028}b: 2\n");
	assert!(error.contains("U+2028"), "{error}");
	assert!(error.contains("line 2, column 9"), "{error}");
}

#[test]
fn an_eight_digit_escape_for_a_private_use_character_reserves_it() {
	let error = refusal("x: \"\\U0000E000A''0\\U0000E001\"\na: 1 # n\u{2028}b: 2\n");
	assert!(error.contains("U+2028"), "{error}");
	assert!(error.contains("line 2, column 9"), "{error}");
}

#[test]
fn a_crlf_break_at_the_end_of_a_line_is_located_on_that_line() {
	let error = refusal("a: 1\r\nb: 2\u{2028}\r\n");
	assert!(error.contains("line 2, column 5"), "{error}");
}

#[test]
fn a_multibyte_character_before_a_break_counts_once() {
	let error = refusal("a: \u{e9}\u{2028}b: 2\n");
	assert!(error.contains("line 1, column 5"), "{error}");
}

#[test]
fn every_private_use_character_taken_fails_closed_without_a_panic() {
	let all: String = ('\u{e000}'..='\u{f8ff}').collect();
	let content = format!("{all}\u{2028}a: b\n");
	let error = refusal(&content);
	assert!(error.contains("could not confirm"), "{error}");
}
