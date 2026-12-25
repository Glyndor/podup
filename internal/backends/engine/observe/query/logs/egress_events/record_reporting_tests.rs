//! Record tests for what the reader reports about the lines it does not read:
//! the format version a line carries, a verdict it does not know, a repeated
//! key, a byte order mark, and the text a proxy wrote on its standard error.

use super::tests::{read, DENIED, DENIED_OUT, LISTENING, MALFORMED_ONE};
use super::*;

/// The skipped record of one named version, lines of that version counted.
fn named(version: u64, lines: u64) -> String {
	format!(
		r#"{{"v":1,"event":"egress_skipped","project":"demo","service":"web","reason":"line_version_{version}","detail":"lines written in format version {version}, which this podup does not read: update podup","lines":{lines}}}"#
	)
}

/// The `detail` of each record that carries one, in order.
fn details(out: &[Record]) -> Vec<String> {
	out.iter()
		.filter_map(|record| {
			let value: Value = serde_json::from_str(&record.json().unwrap()).unwrap();
			value["detail"].as_str().map(str::to_string)
		})
		.collect()
}

#[test]
fn a_line_of_another_version_names_that_version() {
	assert_eq!(
		read(false, "{\"v\":2,\"time\":1,\"event\":\"connect\"}\n"),
		[named(2, 1)]
	);
}

#[test]
fn at_most_three_versions_are_named_and_the_lines_of_the_rest_are_counted_together() {
	let log = "{\"v\":2,\"time\":1}\n{\"v\":3,\"time\":1}\n{\"v\":4,\"time\":1}\n\
	           {\"v\":5,\"time\":1}\n{\"v\":4,\"time\":1}\n{\"v\":6,\"time\":1}\n";
	assert_eq!(
		read(false, log),
		[
			named(2, 1),
			named(3, 1),
			named(4, 2),
			r#"{"v":1,"event":"egress_skipped","project":"demo","service":"web","reason":"line_versions_more","detail":"lines written in further format versions, which this podup does not read: update podup","lines":2}"#
				.to_string(),
		]
	);
}

#[test]
fn a_version_that_is_not_a_usable_number_is_no_usable_version() {
	let log = "{\"v\":0,\"time\":1}\n{\"v\":-1,\"time\":1}\n{\"v\":1.5,\"time\":1}\n\
	           {\"v\":\"2\",\"time\":1}\n{\"v\":10000,\"time\":1}\n";
	assert_eq!(
		read(false, log),
		[
			r#"{"v":1,"event":"egress_skipped","project":"demo","service":"web","reason":"no_usable_version","lines":5}"#
		]
	);
}

#[test]
fn the_highest_named_version_is_9999() {
	assert_eq!(read(false, "{\"v\":9999,\"time\":1}\n"), [named(9999, 1)]);
}

#[test]
fn a_connect_line_with_a_verdict_this_reader_does_not_know_asks_for_an_update() {
	let line = r#"{"v":1,"time":1,"event":"connect","host":"a","port":1,"verdict":"maybe","reason":"rule"}"#;
	assert_eq!(
		read(false, &format!("{line}\n")),
		[
			r#"{"v":1,"event":"egress_skipped","project":"demo","service":"web","reason":"unknown_verdict","detail":"lines with a verdict this podup does not read: a newer proxy wrote them, update podup","lines":1}"#
		]
	);
}

#[test]
fn a_version_ahead_of_a_record_is_not_a_cut_log() {
	assert_eq!(
		read(true, &format!("{{\"v\":2,\"time\":1}}\n{DENIED}")),
		[DENIED_OUT.to_string(), named(2, 1)]
	);
}

#[test]
fn a_dropped_report_then_a_version_line_names_the_cut_and_the_version() {
	assert_eq!(
		read(
			true,
			"{\"v\":1,\"time\":3,\"event\":\"dropped\",\"lines\":7}\n{\"v\":2,\"time\":4}\n"
		),
		[
			r#"{"v":1,"event":"egress_gap","time":3,"project":"demo","service":"web","reason":"lines_dropped","lines":7}"#.to_string(),
			r#"{"v":1,"event":"egress_gap","time":3,"project":"demo","service":"web","reason":"history_truncated"}"#.to_string(),
			named(2, 1),
		]
	);
}

#[test]
fn a_followed_read_reports_two_malformed_lines_at_once_and_at_the_end() {
	let mut lines = Lines::new("demo", "web", false, false, true);
	let first = lines.push(b"not json\nalso not json\n");
	assert_eq!(
		first.iter().map(|r| r.json().unwrap()).collect::<Vec<_>>(),
		[MALFORMED_ONE]
	);
	let rest: Vec<String> = lines.finish().iter().map(|r| r.json().unwrap()).collect();
	assert_eq!(rest, [MALFORMED_ONE]);
}

#[test]
fn a_repeated_key_makes_the_line_malformed_in_either_order() {
	let version_first = r#"{"v":2,"time":1,"event":"connect","v":1,"host":"a","port":1,"verdict":"denied","reason":"rule"}"#;
	let version_last = r#"{"v":1,"time":1,"event":"connect","v":2,"host":"a","port":1,"verdict":"denied","reason":"rule"}"#;
	let host_twice = r#"{"v":1,"time":1,"event":"connect","host":"a","host":"b","port":1,"verdict":"denied","reason":"rule"}"#;
	for line in [version_first, version_last, host_twice] {
		assert_eq!(read(false, &format!("{line}\n")), [MALFORMED_ONE], "{line}");
	}
}

#[test]
fn a_repeated_key_inside_a_nested_value_is_not_read_so_it_is_not_checked() {
	let line = r#"{"v":1,"time":1,"event":"connect","host":"a","port":1,"verdict":"denied","reason":"rule","extra":{"x":1,"x":2}}"#;
	let out = read(false, &format!("{line}\n"));
	assert_eq!(out.len(), 1, "{out:?}");
	assert!(out[0].contains(r#""host":"a""#), "{out:?}");
}

#[test]
fn a_byte_order_mark_at_the_head_is_not_part_of_the_first_line() {
	let log = format!("\u{feff}{LISTENING}{DENIED}");
	assert_eq!(read(true, &log), [DENIED_OUT]);
}

#[test]
fn a_byte_order_mark_split_between_chunks_is_still_dropped() {
	let mut lines = Lines::new("demo", "web", true, false, false);
	let text = format!("\u{feff}{LISTENING}{DENIED}");
	let mut out = Vec::new();
	for chunk in text.as_bytes().chunks(2) {
		out.extend(lines.push(chunk));
	}
	out.extend(lines.finish());
	let json: Vec<String> = out.iter().map(|record| record.json().unwrap()).collect();
	assert_eq!(json, [DENIED_OUT]);
}

#[test]
fn a_character_split_between_two_stderr_frames_is_decoded_whole() {
	let mut lines = Lines::new("demo", "web", false, false, false);
	lines.stderr(&[0xC3]);
	lines.stderr(&[0xA9, b'\n']);
	assert_eq!(details(&lines.finish()), ["é"]);
}

#[test]
fn a_three_byte_character_split_across_stderr_frames_is_decoded_whole() {
	let mut lines = Lines::new("demo", "web", false, false, false);
	lines.stderr(&[0xE2, 0x82]);
	lines.stderr(&[0xAC, b'\n']);
	assert_eq!(details(&lines.finish()), ["€"]);
}

#[test]
fn an_invalid_byte_in_the_middle_of_stderr_is_one_replacement_character() {
	let mut lines = Lines::new("demo", "web", false, false, false);
	lines.stderr(b"a\xffb\n");
	assert_eq!(details(&lines.finish()), ["a\u{FFFD}b"]);
}

#[test]
fn an_invalid_byte_at_the_head_of_stderr_is_kept_as_a_replacement_character() {
	let mut lines = Lines::new("demo", "web", false, false, false);
	lines.stderr(b"\xffboom\n");
	assert_eq!(details(&lines.finish()), ["\u{FFFD}boom"]);
}

#[test]
fn a_character_that_never_completes_is_flushed_as_a_replacement_character() {
	let mut lines = Lines::new("demo", "web", false, false, false);
	lines.stderr(b"x\xC3");
	// The text before the held-back byte is a piece of its own, as partial pieces are.
	assert_eq!(details(&lines.finish()), ["x", "\u{FFFD}"]);
}

#[test]
fn a_host_with_carriage_return_and_line_feed_is_one_table_row() {
	let log = r#"{"v":1,"time":1,"event":"connect","host":"a\r\nb","port":1,"verdict":"denied","reason":"rule"}
"#;
	let mut lines = Lines::new("demo", "web", false, false, false);
	let records = lines.push(log.as_bytes());
	let row = records[0].row();
	assert!(!row.contains('\r') && !row.contains('\n'), "{row:?}");
	assert!(row.contains(r"a\r\nb"), "{row}");
}

#[test]
fn a_stderr_line_with_a_carriage_return_is_one_table_row_and_the_json_escapes_it() {
	let mut lines = Lines::new("demo", "web", false, false, false);
	lines.stderr(b"ok\rFORGED 2026 egress_denied\n");
	let out = lines.finish();
	assert_eq!(out.len(), 1);
	let row = out[0].row();
	assert!(!row.contains('\r'), "{row:?}");
	assert!(out[0]
		.json()
		.unwrap()
		.contains(r#""detail":"ok\rFORGED 2026 egress_denied""#));
}

#[test]
fn blank_stderr_pieces_take_no_slot() {
	let mut lines = Lines::new("demo", "web", false, false, false);
	lines.stderr(b"a\n \r\n\r\nb\n");
	assert_eq!(details(&lines.finish()), ["a", "b"]);
}

#[test]
fn a_stdout_character_split_across_frames_is_decoded_whole() {
	let log = r#"{"v":1,"time":1,"event":"connect","host":"é.example","port":1,"verdict":"denied","reason":"rule"}
"#;
	let mut lines = Lines::new("demo", "web", false, false, false);
	let bytes = log.as_bytes();
	let split = bytes.iter().position(|&b| b == 0xC3).unwrap() + 1;
	let mut records = lines.push(&bytes[..split]);
	records.extend(lines.push(&bytes[split..]));
	records.extend(lines.finish());
	assert_eq!(records.len(), 1);
	assert!(records[0].json().unwrap().contains(r#""host":"é.example""#));
}

#[test]
fn a_proxy_error_is_cut_to_the_same_limit_in_the_table_and_in_the_json() {
	let detail = Record::proxy_error("demo", "web", &"x".repeat(300));
	let row = detail.row();
	assert!(row.ends_with(&"x".repeat(253)), "{row}");
	assert!(!row.contains(&"x".repeat(254)), "{row}");
	let json = detail.json().unwrap();
	assert!(json.contains(&format!(r#""detail":"{}""#, "x".repeat(253))));
	assert!(!json.contains(&"x".repeat(254)));
}

#[test]
fn a_line_count_is_shown_whole_in_the_table_and_the_json() {
	let mut lines = Lines::new("demo", "web", false, false, false);
	let out = lines.push(b"{\"v\":1,\"time\":3,\"event\":\"dropped\",\"lines\":1234567890}\n");
	assert_eq!(out.len(), 1);
	assert!(out[0].row().contains("1234567890"), "{}", out[0].row());
	assert!(out[0].json().unwrap().contains(r#""lines":1234567890"#));
	let max = format!(
		"{{\"v\":1,\"time\":3,\"event\":\"dropped\",\"lines\":{}}}\n",
		u64::MAX
	);
	let out = Lines::new("demo", "web", false, false, false).push(max.as_bytes());
	assert!(
		out[0].row().contains(&u64::MAX.to_string()),
		"{}",
		out[0].row()
	);
}

#[test]
fn only_the_last_five_lines_a_proxy_wrote_on_stderr_are_kept() {
	let mut lines = Lines::new("demo", "web", false, false, false);
	let text: String = (1..=7).map(|n| format!("error {n}\n")).collect();
	lines.stderr(text.as_bytes());
	let out = lines.finish();
	let json: String = out.iter().map(|record| record.json().unwrap()).collect();
	assert_eq!(out.len(), 5, "{json}");
	assert!(json.contains(r#""detail":"error 3""#), "{json}");
	assert!(json.contains(r#""detail":"error 7""#), "{json}");
	assert!(!json.contains("error 2"), "{json}");
}

#[test]
fn a_stderr_line_split_between_two_chunks_is_kept_as_two_lines() {
	let mut lines = Lines::new("demo", "web", false, false, false);
	lines.stderr(b"abc");
	lines.stderr(b"def\n");
	assert_eq!(details(&lines.finish()), ["abc", "def"]);
}

#[test]
fn the_detail_of_a_proxy_is_escaped_and_cut() {
	let detail = Record::proxy_error(
		"demo",
		"web",
		"podup-egress: cannot read the rules file\n\u{1b}[31m",
	);
	let json = detail.json().unwrap();
	assert!(!json.contains('\n') && !json.contains('\u{1b}'), "{json}");
	assert!(detail.row().contains("cannot read the rules file"));
	assert!(!detail.row().contains('\u{1b}'), "{}", detail.row());
}

/// One character of each class the JSON form must escape, and the classes the
/// table escapes: C1 controls, DEL, bidirectional marks, zero-width characters,
/// line separators, the interlinear annotation marks, tags and unassigned code points.
const ESCAPED: &[char] = &[
	'\u{7f}',
	'\u{80}',
	'\u{9b}',
	'\u{9f}',
	'\u{61c}',
	'\u{200b}',
	'\u{200f}',
	'\u{202a}',
	'\u{202e}',
	'\u{2028}',
	'\u{2029}',
	'\u{2060}',
	'\u{2065}',
	'\u{2069}',
	'\u{feff}',
	'\u{fff9}',
	'\u{fffb}',
	'\u{e0000}',
	'\u{e0001}',
	'\u{e007f}',
];

/// The `\uXXXX` escape of a character, a surrogate pair above U+FFFF.
fn escape_of(c: char) -> String {
	let mut buf = [0_u16; 2];
	c.encode_utf16(&mut buf)
		.iter()
		.map(|unit| format!("\\u{unit:04x}"))
		.collect()
}

#[test]
fn the_json_form_escapes_every_character_the_table_escapes() {
	for &c in ESCAPED {
		let json = Record::proxy_error("demo", "web", &format!("a{c}b"))
			.json()
			.unwrap();
		assert!(!json.contains(c), "{c:?} is raw in {json}");
		assert!(
			json.contains(&format!("a{}b", escape_of(c))),
			"{c:?}: {json}"
		);
	}
}

#[test]
fn the_json_form_parses_back_to_the_value_the_proxy_wrote() {
	let mut texts: Vec<String> = ESCAPED.iter().map(|c| format!("a{c}b")).collect();
	texts.push("café 🙂".to_string());
	for text in texts {
		let json = Record::proxy_error("demo", "web", &text).json().unwrap();
		let value: Value = serde_json::from_str(&json).unwrap();
		assert_eq!(value["detail"], text.as_str(), "{json}");
	}
}

#[test]
fn a_plain_accented_letter_and_an_emoji_are_not_escaped() {
	let json = Record::proxy_error("demo", "web", "café 🙂")
		.json()
		.unwrap();
	assert!(json.contains("café 🙂"), "{json}");
}

#[test]
fn a_bidirectional_override_in_a_host_is_escaped_in_json_and_absent_from_the_table() {
	let log = r#"{"v":1,"time":1,"event":"connect","host":"a\u202eb\u200bc","port":1,"verdict":"denied","reason":"rule"}
"#;
	let mut lines = Lines::new("demo", "web", false, false, false);
	let records = lines.push(log.as_bytes());
	let json = records[0].json().unwrap();
	assert!(json.contains(r"a\u202eb\u200bc"), "{json}");
	let value: Value = serde_json::from_str(&json).unwrap();
	assert_eq!(value["host"], "a\u{202e}b\u{200b}c");
	let row = records[0].row();
	assert!(
		!row.contains('\u{202e}') && !row.contains('\u{200b}'),
		"{row:?}"
	);
}

#[test]
fn a_stderr_detail_with_c1_and_bidirectional_characters_is_one_table_row_without_them() {
	let mut lines = Lines::new("demo", "web", false, false, false);
	lines.stderr("ok\u{9b}31m \u{202e}X\n".as_bytes());
	let out = lines.finish();
	assert_eq!(out.len(), 1);
	let row = out[0].row();
	assert!(
		!row.contains('\u{9b}') && !row.contains('\u{202e}'),
		"{row:?}"
	);
	assert!(!row.contains('\n') && !row.contains('\r'), "{row:?}");
}

#[test]
fn a_four_byte_character_split_after_one_two_or_three_bytes_decodes_whole() {
	let bytes = "😀".as_bytes();
	for cut in 1..=3 {
		let rest: Vec<u8> = bytes[cut..].iter().chain(b"\n").copied().collect();
		let mut lines = Lines::new("demo", "web", false, false, false);
		lines.stderr(&bytes[..cut]);
		lines.stderr(&rest);
		assert_eq!(details(&lines.finish()), ["😀"], "cut after {cut} bytes");
	}
}

#[test]
fn two_dropped_reports_in_a_row_are_two_gaps_and_a_cut_log() {
	let log = "{\"v\":1,\"time\":3,\"event\":\"dropped\",\"lines\":7}\n{\"v\":1,\"time\":4,\"event\":\"dropped\",\"lines\":2}\n";
	assert_eq!(
		read(true, log),
		[
			r#"{"v":1,"event":"egress_gap","time":3,"project":"demo","service":"web","reason":"lines_dropped","lines":7}"#,
			r#"{"v":1,"event":"egress_gap","time":3,"project":"demo","service":"web","reason":"history_truncated"}"#,
			r#"{"v":1,"event":"egress_gap","time":4,"project":"demo","service":"web","reason":"lines_dropped","lines":2}"#,
		]
	);
}

#[test]
fn a_project_and_a_service_name_are_cut_to_the_field_bound() {
	let mut lines = Lines::new(&"p".repeat(300), &"s".repeat(300), false, false, false);
	let json = lines.push(DENIED.as_bytes())[0].json().unwrap();
	let bounded = format!(
		r#""project":"{}","service":"{}""#,
		"p".repeat(253),
		"s".repeat(253)
	);
	assert!(json.contains(&bounded), "{json}");
}

/// The details of the records a proxy's standard error gives, fed in `chunks`.
fn stderr_details(chunks: &[&[u8]]) -> Vec<String> {
	let mut lines = Lines::new("demo", "web", false, false, false);
	for chunk in chunks {
		lines.stderr(chunk);
	}
	details(&lines.finish())
}

#[test]
fn a_character_held_between_stderr_chunks_is_decoded_whole() {
	assert_eq!(stderr_details(&[b"\xE2", b"a\n"]), ["\u{FFFD}a"]);
	assert_eq!(stderr_details(&[b"ok\n\xE2", b"\x82\xAC\n"]), ["ok", "€"]);
	assert_eq!(stderr_details(&[b"\xC3", b"", b"\xA9\n"]), ["é"]);
	assert_eq!(stderr_details(&[b"x\xC3", b"\n"]), ["x", "\u{FFFD}"]);
	assert_eq!(stderr_details(&[b"\x80", b"ok\n"]), ["\u{FFFD}", "ok"]);
}

#[test]
fn the_five_kept_stderr_lines_are_counted_across_chunks() {
	let kept = stderr_details(&[b"one\ntwo\nthree\n", b"four\nfive\nsix\n"]);
	assert_eq!(kept, ["two", "three", "four", "five", "six"]);
	let split = stderr_details(&[b"one\ntwo\nthree\nfour\npart", b"rest\n"]);
	assert_eq!(split, ["two", "three", "four", "part", "rest"]);
	let held = stderr_details(&[b"one\ntwo\nthree\nfour\nfive\n\xC3"]);
	assert_eq!(held, ["two", "three", "four", "five", "\u{FFFD}"]);
}

#[test]
fn only_the_carriage_return_of_a_stderr_line_is_trimmed() {
	assert_eq!(stderr_details(&[b"ok\r\nnext\n"]), ["ok", "next"]);
	assert_eq!(stderr_details(&[b"ok\r", b"\nnext\n"]), ["ok", "next"]);
	assert_eq!(stderr_details(&[b"boom   \n"]), ["boom   "]);
}

#[test]
fn the_stderr_text_is_reported_once_however_often_the_log_ends() {
	let mut lines = Lines::new("demo", "web", false, false, false);
	lines.stderr(b"boom\n");
	assert_eq!(details(&lines.finish()), ["boom"]);
	assert!(details(&lines.finish()).is_empty());
}

#[test]
fn a_stderr_line_is_cut_to_the_field_bound_when_it_is_kept() {
	let text = format!("{}\n", "x".repeat(300));
	assert_eq!(stderr_details(&[text.as_bytes()]), ["x".repeat(253)]);
	// The cut at 253 bytes falls inside the euro sign, which is then dropped whole.
	let euro = format!("{}€\n", "a".repeat(252));
	assert_eq!(stderr_details(&[euro.as_bytes()]), ["a".repeat(252)]);
}

#[test]
fn unsafe_characters_at_the_edges_of_a_detail_are_escaped_and_parse_back() {
	for text in [
		"\u{202e}\u{200b}",
		"\u{202e}é",
		"\u{202e}boom",
		"boom\u{202e}",
		"\u{202e}",
		"\u{202e}\nboom",
		"x\u{e0001}",
		"\u{202e}\u{202e}",
		"\u{1f469}\u{200d}\u{1f4bb}",
		"he said \"hi\" \\ bye",
		"\u{202e}\"quoted\\path\"",
	] {
		let json = Record::proxy_error("demo", "web", text).json().unwrap();
		let raw = |c: char| matches!(c, '\u{202e}' | '\u{200b}' | '\u{200d}' | '\u{e0001}' | '\n');
		assert!(!json.contains(raw), "{text:?} is raw in {json}");
		let value: Value = serde_json::from_str(&json).unwrap();
		assert_eq!(value["detail"], text, "{json}");
	}
}
