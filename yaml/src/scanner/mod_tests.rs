//! Tests of the scanner's character helpers, document markers and token streams:
//! the helpers on scanners prepared by `primed`, the streams through `dump`.
//! Follows libyaml's `scanner.c`; see `yaml/LICENSE-libyaml`.

use super::*;

fn at(line: usize, column: usize, index: usize) -> Mark {
	Mark {
		index,
		line,
		column,
	}
}

#[test]
fn read_line_turns_a_crlf_pair_into_one_line_feed() {
	let mut s = primed("\r\nx", 0);
	let mut out = String::new();
	s.read_line(&mut out);
	assert_eq!(out, "\n");
	assert_eq!(s.mark(), at(1, 0, 2));
}

#[test]
fn read_line_turns_a_lone_cr_into_a_line_feed() {
	let mut s = primed("\rx", 0);
	let mut out = String::new();
	s.read_line(&mut out);
	assert_eq!(out, "\n");
	assert_eq!(s.mark(), at(1, 0, 1));
}

#[test]
fn read_line_turns_a_lf_into_a_line_feed() {
	let mut s = primed("\nx", 0);
	let mut out = String::new();
	s.read_line(&mut out);
	assert_eq!(out, "\n");
	assert_eq!(s.mark(), at(1, 0, 1));
}

#[test]
fn read_line_turns_nel_into_a_line_feed() {
	let mut s = primed("\u{85}x", 0);
	let mut out = String::new();
	s.read_line(&mut out);
	assert_eq!(out, "\n");
	assert_eq!(s.mark(), at(1, 0, 2));
}

#[test]
fn read_line_keeps_ls() {
	let mut s = primed("\u{2028}x", 0);
	let mut out = String::new();
	s.read_line(&mut out);
	assert_eq!(out, "\u{2028}");
	assert_eq!(s.mark(), at(1, 0, 3));
}

#[test]
fn read_line_keeps_ps() {
	let mut s = primed("\u{2029}x", 0);
	let mut out = String::new();
	s.read_line(&mut out);
	assert_eq!(out, "\u{2029}");
	assert_eq!(s.mark(), at(1, 0, 3));
}

#[test]
fn read_line_leaves_a_plain_character_alone() {
	let mut s = primed("a", 0);
	let mut out = String::new();
	s.read_line(&mut out);
	assert_eq!(out, "");
	assert_eq!(s.mark(), at(0, 0, 0));
}

#[test]
fn read_copies_one_character_of_several_bytes() {
	let mut s = primed("\u{e9}b", 0);
	let mut out = String::new();
	s.read(&mut out);
	assert_eq!(out, "\u{e9}");
	assert_eq!(s.mark(), at(0, 1, 2));
}

#[test]
fn read_at_the_end_copies_nothing() {
	let mut s = primed("", 0);
	let mut out = String::new();
	s.read(&mut out);
	assert_eq!(out, "");
	assert_eq!(s.mark(), at(0, 0, 0));
}

#[test]
fn is_word_takes_ascii_letters_digits_underscore_and_dash() {
	assert!(is_word(Some('a')));
	assert!(is_word(Some('Z')));
	assert!(is_word(Some('9')));
	assert!(is_word(Some('_')));
	assert!(is_word(Some('-')));
	assert!(!is_word(Some('.')));
	assert!(!is_word(Some(':')));
	assert!(!is_word(Some('\u{e9}')));
	assert!(!is_word(None));
}

#[test]
fn is_blank_takes_space_and_tab_only() {
	assert!(is_blank(Some(' ')));
	assert!(is_blank(Some('\t')));
	assert!(!is_blank(Some('\n')));
	assert!(!is_blank(None));
}

#[test]
fn is_blankz_takes_blanks_breaks_and_the_end() {
	assert!(is_blankz(None));
	assert!(is_blankz(Some('\u{2028}')));
	assert!(is_blankz(Some('\t')));
	assert!(!is_blankz(Some('a')));
}

#[test]
fn is_breakz_takes_the_end_and_breaks() {
	assert!(is_breakz(None));
	assert!(is_breakz(Some('\r')));
	assert!(!is_breakz(Some(' ')));
}

#[test]
fn three_dashes_at_column_zero_open_a_document() {
	let s = primed("---", 0);
	assert_eq!(s.document_indicator(), Some(TokenKind::DocumentStart));
}

#[test]
fn three_dots_before_a_tab_close_a_document() {
	let s = primed("...\t", 0);
	assert_eq!(s.document_indicator(), Some(TokenKind::DocumentEnd));
}

#[test]
fn three_dashes_followed_by_a_character_are_not_a_marker() {
	let s = primed("---x", 0);
	assert_eq!(s.document_indicator(), None);
}

#[test]
fn two_dots_are_not_a_marker() {
	let s = primed("..", 0);
	assert_eq!(s.document_indicator(), None);
}

#[test]
fn a_marker_indented_by_one_column_is_not_a_marker() {
	let s = primed(" ---", 1);
	assert_eq!(s.document_indicator(), None);
}

#[test]
fn the_start_of_the_stream_is_queued_at_the_origin() {
	let s = primed("", 0);
	assert_eq!(s.queue_dump(), "StreamStart 0:0:0-0:0:0");
}

/// Rows of the token table read by `dump`: identifier, input, expected dump.
const MARK_ROWS: &[(&str, &str, &str)] = &[
	(
		"M01",
		"",
		r###"StreamStart 0:0:0-0:0:0 ; StreamEnd 0:0:0-0:0:0"###,
	),
	(
		"M02",
		"\n",
		r###"StreamStart 0:0:0-0:0:0 ; StreamEnd 1:0:1-1:0:1"###,
	),
	(
		"M03",
		"# only a comment",
		r###"StreamStart 0:0:0-0:0:0 ; StreamEnd 1:0:16-1:0:16"###,
	),
	(
		"M04",
		"# c\r\n# d\r\n",
		r###"StreamStart 0:0:0-0:0:0 ; StreamEnd 2:0:10-2:0:10"###,
	),
	(
		"M05",
		"---",
		r###"StreamStart 0:0:0-0:0:0 ; DocumentStart 0:0:0-0:3:3 ; StreamEnd 1:0:3-1:0:3"###,
	),
	(
		"M06",
		"--- \n...\n",
		r###"StreamStart 0:0:0-0:0:0 ; DocumentStart 0:0:0-0:3:3 ; DocumentEnd 1:0:5-1:3:8 ; StreamEnd 2:0:9-2:0:9"###,
	),
	(
		"M07",
		"...",
		r###"StreamStart 0:0:0-0:0:0 ; DocumentEnd 0:0:0-0:3:3 ; StreamEnd 1:0:3-1:0:3"###,
	),
	(
		"M08",
		"- ",
		r###"StreamStart 0:0:0-0:0:0 ; BlockSequenceStart 0:0:0-0:0:0 ; BlockEntry 0:0:0-0:1:1 ; BlockEnd 1:0:2-1:0:2 ; StreamEnd 1:0:2-1:0:2"###,
	),
	(
		"M09",
		"-\n-\n",
		r###"StreamStart 0:0:0-0:0:0 ; BlockSequenceStart 0:0:0-0:0:0 ; BlockEntry 0:0:0-0:1:1 ; BlockEntry 1:0:2-1:1:3 ; BlockEnd 2:0:4-2:0:4 ; StreamEnd 2:0:4-2:0:4"###,
	),
	(
		"M10",
		"- - \n",
		r###"StreamStart 0:0:0-0:0:0 ; BlockSequenceStart 0:0:0-0:0:0 ; BlockEntry 0:0:0-0:1:1 ; BlockSequenceStart 0:2:2-0:2:2 ; BlockEntry 0:2:2-0:3:3 ; BlockEnd 1:0:5-1:0:5 ; BlockEnd 1:0:5-1:0:5 ; StreamEnd 1:0:5-1:0:5"###,
	),
	(
		"M11",
		"? \n: \n",
		r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:1:1 ; Value 1:0:3-1:1:4 ; BlockEnd 2:0:6-2:0:6 ; StreamEnd 2:0:6-2:0:6"###,
	),
	(
		"M12",
		": ",
		r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 0:0:0-0:0:0 ; Value 0:0:0-0:1:1 ; BlockEnd 1:0:2-1:0:2 ; StreamEnd 1:0:2-1:0:2"###,
	),
	(
		"M13",
		"  - \n- ",
		r###"StreamStart 0:0:0-0:0:0 ; BlockSequenceStart 0:2:2-0:2:2 ; BlockEntry 0:2:2-0:3:3 ; BlockEnd 1:0:5-1:0:5 ; BlockSequenceStart 1:0:5-1:0:5 ; BlockEntry 1:0:5-1:1:6 ; BlockEnd 2:0:7-2:0:7 ; StreamEnd 2:0:7-2:0:7"###,
	),
	(
		"M14",
		"- \n  - \n- ",
		r###"StreamStart 0:0:0-0:0:0 ; BlockSequenceStart 0:0:0-0:0:0 ; BlockEntry 0:0:0-0:1:1 ; BlockSequenceStart 1:2:5-1:2:5 ; BlockEntry 1:2:5-1:3:6 ; BlockEnd 2:0:8-2:0:8 ; BlockEntry 2:0:8-2:1:9 ; BlockEnd 3:0:10-3:0:10 ; StreamEnd 3:0:10-3:0:10"###,
	),
	(
		"M15",
		"\t",
		r###"StreamStart 0:0:0-0:0:0 ; ERR found character that cannot start any token, while scanning for the next token @0"###,
	),
	(
		"M16",
		"@",
		r###"StreamStart 0:0:0-0:0:0 ; ERR found character that cannot start any token, while scanning for the next token @0"###,
	),
	(
		"M17",
		"`",
		r###"StreamStart 0:0:0-0:0:0 ; ERR found character that cannot start any token, while scanning for the next token @0"###,
	),
	(
		"M18",
		"- @",
		r###"StreamStart 0:0:0-0:0:0 ; BlockSequenceStart 0:0:0-0:0:0 ; BlockEntry 0:0:0-0:1:1 ; ERR found character that cannot start any token at line 1 column 3, while scanning for the next token @2"###,
	),
	(
		"M19",
		"- \t- ",
		r###"StreamStart 0:0:0-0:0:0 ; BlockSequenceStart 0:0:0-0:0:0 ; BlockEntry 0:0:0-0:1:1 ; ERR found character that cannot start any token at line 1 column 3, while scanning for the next token @2"###,
	),
	(
		"M20",
		"  \n  ? ",
		r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 1:2:5-1:2:5 ; Key 1:2:5-1:3:6 ; BlockEnd 2:0:7-2:0:7 ; StreamEnd 2:0:7-2:0:7"###,
	),
	(
		"M21",
		"-\r\n-\u{2028}-\u{85}- ",
		r###"StreamStart 0:0:0-0:0:0 ; BlockSequenceStart 0:0:0-0:0:0 ; BlockEntry 0:0:0-0:1:1 ; BlockEntry 1:0:3-1:1:4 ; BlockEntry 2:0:7-2:1:8 ; BlockEntry 3:0:10-3:1:11 ; BlockEnd 4:0:12-4:0:12 ; StreamEnd 4:0:12-4:0:12"###,
	),
	(
		"M22",
		"? ? ",
		r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:1:1 ; BlockMappingStart 0:2:2-0:2:2 ; Key 0:2:2-0:3:3 ; BlockEnd 1:0:4-1:0:4 ; BlockEnd 1:0:4-1:0:4 ; StreamEnd 1:0:4-1:0:4"###,
	),
	(
		"M23",
		"- : ",
		r###"StreamStart 0:0:0-0:0:0 ; BlockSequenceStart 0:0:0-0:0:0 ; BlockEntry 0:0:0-0:1:1 ; BlockMappingStart 0:2:2-0:2:2 ; Value 0:2:2-0:3:3 ; BlockEnd 1:0:4-1:0:4 ; BlockEnd 1:0:4-1:0:4 ; StreamEnd 1:0:4-1:0:4"###,
	),
];

#[test]
fn marks_and_markers_are_read_as_the_table_says() {
	for (id, input, expected) in MARK_ROWS {
		assert_eq!(dump(input, Limits::default()), *expected, "row {id}");
	}
}

/// Rows of the table for control characters, read by `dump`.
const CHARACTER_ROWS: &[(&str, &str, &str)] = &[
	(
		"C01",
		"\u{1}",
		r###"ERR control characters are not allowed @0"###,
	),
	(
		"C02",
		"- \u{1}",
		r###"StreamStart 0:0:0-0:0:0 ; ERR control characters are not allowed at line 1 column 3 @2"###,
	),
	(
		"C03",
		"# \u{1}",
		r###"StreamStart 0:0:0-0:0:0 ; ERR control characters are not allowed at line 1 column 3 @2"###,
	),
	(
		"C04",
		"@\u{1}",
		r###"StreamStart 0:0:0-0:0:0 ; ERR control characters are not allowed at line 1 column 2 @1"###,
	),
];

#[test]
fn control_characters_are_refused_as_the_table_says() {
	for (id, input, expected) in CHARACTER_ROWS {
		assert_eq!(dump(input, Limits::default()), *expected, "row {id}");
	}
}

/// Rows of the table for byte order marks read by the shipped policy.
const SHIPPED_BOM_ROWS: &[(&str, &str, &str)] = &[
	(
		"O01",
		"\u{feff}- ",
		r###"StreamStart 0:0:0-0:0:0 ; BlockSequenceStart 0:0:3-0:0:3 ; BlockEntry 0:0:3-0:1:4 ; BlockEnd 1:0:5-1:0:5 ; StreamEnd 1:0:5-1:0:5"###,
	),
	(
		"O03",
		"- \n\u{feff}- ",
		r###"StreamStart 0:0:0-0:0:0 ; BlockSequenceStart 0:0:0-0:0:0 ; BlockEntry 0:0:0-0:1:1 ; BlockEntry 1:0:6-1:1:7 ; BlockEnd 2:0:8-2:0:8 ; StreamEnd 2:0:8-2:0:8"###,
	),
	(
		"O05",
		"\u{feff}- @",
		r###"StreamStart 0:0:0-0:0:0 ; BlockSequenceStart 0:0:3-0:0:3 ; BlockEntry 0:0:3-0:1:4 ; ERR found character that cannot start any token at line 1 column 3, while scanning for the next token @5"###,
	),
];

#[test]
fn byte_order_marks_are_stepped_over_as_the_shipped_policy_does() {
	for (id, input, expected) in SHIPPED_BOM_ROWS {
		assert_eq!(dump(input, Limits::default()), *expected, "row {id}");
	}
}

/// Rows of the table for byte order marks read by the legacy policy. The
/// rows are read through `drain` with the `Legacy` policy.
const LEGACY_BOM_ROWS: &[(&str, &str, &str)] = &[
	(
		"O02",
		"\u{feff}- ",
		r###"StreamStart 0:0:0-0:0:0 ; BlockSequenceStart 0:1:3-0:1:3 ; BlockEntry 0:1:3-0:2:4 ; BlockEnd 1:0:5-1:0:5 ; StreamEnd 1:0:5-1:0:5"###,
	),
	(
		"O04",
		"- \n\u{feff}- ",
		r###"StreamStart 0:0:0-0:0:0 ; BlockSequenceStart 0:0:0-0:0:0 ; BlockEntry 0:0:0-0:1:1 ; BlockSequenceStart 1:1:6-1:1:6 ; BlockEntry 1:1:6-1:2:7 ; BlockEnd 2:0:8-2:0:8 ; BlockEnd 2:0:8-2:0:8 ; StreamEnd 2:0:8-2:0:8"###,
	),
	(
		"O06",
		"\u{feff}- @",
		r###"StreamStart 0:0:0-0:0:0 ; BlockSequenceStart 0:1:3-0:1:3 ; BlockEntry 0:1:3-0:2:4 ; ERR found character that cannot start any token at line 1 column 4, while scanning for the next token @5"###,
	),
];

fn drain_legacy(input: &str) -> String {
	drain(Scanner::with_reader(
		Reader::with_policy::<crate::legacy::Legacy>(input),
		Limits::default(),
	))
}

#[test]
fn byte_order_marks_are_stepped_over_as_the_legacy_policy_does() {
	for (id, input, expected) in LEGACY_BOM_ROWS {
		assert_eq!(drain_legacy(input), *expected, "row {id}");
	}
}

/// The message of O06 is the one the library in use gives for the same input.
#[test]
fn the_legacy_error_of_o06_is_that_of_the_old_library() {
	let error = yaml_serde::from_str::<yaml_serde::Value>("\u{feff}- @")
		.expect_err("the library in use refuses the input");
	assert_eq!(
		error.to_string(),
		"found character that cannot start any token at line 1 column 4, while scanning for the next token"
	);
}

#[test]
fn errors_are_those_of_the_old_library() {
	for input in ["\t", "@", "`", "- @", "- \t- "] {
		assert_old_library_agrees(input);
	}
}

#[test]
fn nothing_is_read_after_the_stream_end() {
	let mut scanner = Scanner::new("", Limits::default());
	let mut last = None;
	while let Some(token) = scanner.next_token().expect("no error") {
		last = Some(token.kind);
	}
	assert_eq!(last, Some(TokenKind::StreamEnd));
	assert_eq!(scanner.next_token().expect("no error"), None);
	assert_eq!(scanner.next_token().expect("no error"), None);
}

#[test]
fn nothing_is_read_after_an_error() {
	let mut scanner = Scanner::new("\u{1}", Limits::default());
	assert!(scanner.next_token().is_err());
	assert_eq!(scanner.next_token().expect("nothing after an error"), None);
}

#[test]
fn a_peeked_token_is_the_one_taken_next() {
	let mut scanner = Scanner::new("- ", Limits::default());
	let first = scanner.peek_token().expect("no error").cloned();
	let again = scanner.peek_token().expect("no error").cloned();
	assert_eq!(first, again);
	assert_eq!(scanner.next_token().expect("no error"), first);
}

#[test]
fn a_long_comment_is_passed_in_one_pass() {
	let input = "#".to_string() + &"x".repeat(1 << 20);
	let expected = format!(
		"StreamStart 0:0:0-0:0:0 ; StreamEnd 1:0:{len}-1:0:{len}",
		len = input.len()
	);
	assert_eq!(dump(&input, Limits::default()), expected);
}

#[test]
fn a_long_run_of_spaces_is_skipped_in_one_pass() {
	let input = " ".repeat(1 << 20);
	let expected = format!(
		"StreamStart 0:0:0-0:0:0 ; StreamEnd 1:0:{len}-1:0:{len}",
		len = input.len()
	);
	assert_eq!(dump(&input, Limits::default()), expected);
}
