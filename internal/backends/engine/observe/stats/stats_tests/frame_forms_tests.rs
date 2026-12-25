//! The two JSON forms of one `stats` frame: the pretty form that `--no-stream`
//! prints and the compact form that streaming prints. Each test pins what the
//! escaping does to ordinary text, and to a name that holds a character a
//! terminal acts on, in both forms.

use super::super::frame::frame_json_text;
use super::*;

/// A row with only its name set; every other field keeps its default.
fn named(name: &str) -> ContainerStat {
	ContainerStat {
		name: name.into(),
		..Default::default()
	}
}

/// The text of one frame in both forms, each tagged with its `pretty` flag so
/// an assertion can say which form failed.
fn both_forms(rows: &[ContainerStat]) -> Vec<(bool, String)> {
	[false, true]
		.into_iter()
		.map(|pretty| (pretty, frame_json_text(rows, pretty).unwrap()))
		.collect()
}

#[test]
fn compact_form_is_one_line_and_keeps_the_row_order() {
	let rows = vec![named("proj-web-1"), named("proj-db-1")];
	let text = frame_json_text(&rows, false).unwrap();
	assert!(!text.contains('\n'), "compact form spans lines: {text:?}");
	let parsed: serde_json::Value = serde_json::from_str(&text).unwrap();
	assert_eq!(parsed.as_array().map(Vec::len), Some(2), "{text:?}");
	assert_eq!(parsed[0]["Name"], "proj-web-1");
	assert_eq!(parsed[1]["Name"], "proj-db-1");
}

#[test]
fn pretty_form_spans_lines_and_parses_to_the_compact_value() {
	let rows = vec![named("proj-web-1"), named("proj-db-1")];
	let compact = frame_json_text(&rows, false).unwrap();
	let pretty = frame_json_text(&rows, true).unwrap();
	assert!(
		pretty.lines().count() > 1,
		"pretty form is one line: {pretty:?}"
	);
	let compact_value: serde_json::Value = serde_json::from_str(&compact).unwrap();
	let pretty_value: serde_json::Value = serde_json::from_str(&pretty).unwrap();
	assert_eq!(pretty_value, compact_value);
}

#[test]
fn ordinary_non_ascii_names_are_written_as_they_are_in_both_forms() {
	let rows = vec![named("café-日本-🙂"), named("proj-web-1")];
	for (pretty, text) in both_forms(&rows) {
		assert!(
			text.contains("café-日本-🙂"),
			"pretty={pretty}: name not written as it is: {text}"
		);
		assert!(!text.contains("\\u"), "pretty={pretty}: escape in {text}");
	}
}

#[test]
fn quote_backslash_and_escape_text_round_trip_with_no_raw_bidi_override() {
	// `a"b\c`, then the six ASCII characters `\u202e`, then the real U+202E.
	let name = "a\"b\\c\\u202e\u{202e}";
	let rows = vec![named(name)];
	for (pretty, text) in both_forms(&rows) {
		assert!(
			!text.contains('\u{202e}'),
			"pretty={pretty}: raw U+202E in {text:?}"
		);
		let parsed: serde_json::Value = serde_json::from_str(&text).unwrap();
		assert_eq!(parsed[0]["Name"], name, "pretty={pretty}: {text:?}");
	}
}

#[test]
fn no_rows_is_an_empty_array_in_both_forms() {
	for (pretty, text) in both_forms(&[]) {
		assert_eq!(text, "[]", "pretty={pretty}");
	}
}
