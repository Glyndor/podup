//! Tests of byte order marks in the scanner: the rows of the shipped and the
//! legacy tables, and the first character of the stream read against the
//! library in use. Follows libyaml's `scanner.c`; see `yaml/LICENSE-libyaml`.

use super::tests::drain_legacy;
use super::*;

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
		r###"StreamStart 0:0:0-0:0:0 ; BlockSequenceStart 0:0:0-0:0:0 ; BlockEntry 0:0:0-0:1:1 ; ERR a byte order mark is only allowed at the start of the file at line 2 column 1 @3"###,
	),
	(
		"O05",
		"\u{feff}- @",
		r###"StreamStart 0:0:0-0:0:0 ; BlockSequenceStart 0:0:3-0:0:3 ; BlockEntry 0:0:3-0:1:4 ; ERR found character that cannot start any token at line 1 column 3, while scanning for the next token @5"###,
	),
	// A mark after a line break opens a line of its own: refused.
	(
		"O07",
		"a: 1\n\u{feff}b: 2",
		r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:0:0 ; Scalar(Plain,"a") 0:0:0-0:1:1 ; Value 0:1:1-0:2:2 ; Scalar(Plain,"1") 0:3:3-0:4:4 ; ERR a byte order mark is only allowed at the start of the file at line 2 column 1 @5"###,
	),
	// A CR LF pair is one line break: the mark opens line 2 at byte 6.
	(
		"O08",
		"a: 1\r\n\u{feff}b: 2",
		r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:0:0 ; Scalar(Plain,"a") 0:0:0-0:1:1 ; Value 0:1:1-0:2:2 ; Scalar(Plain,"1") 0:3:3-0:4:4 ; ERR a byte order mark is only allowed at the start of the file at line 2 column 1 @6"###,
	),
	// Two line breaks: the mark opens line 3.
	(
		"O09",
		"a: 1\n\n\u{feff}b: 2",
		r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:0:0 ; Scalar(Plain,"a") 0:0:0-0:1:1 ; Value 0:1:1-0:2:2 ; Scalar(Plain,"1") 0:3:3-0:4:4 ; ERR a byte order mark is only allowed at the start of the file at line 3 column 1 @6"###,
	),
	// A mark that opens the line after a comment is refused.
	(
		"O10",
		"# c\n\u{feff}a: 1",
		r###"StreamStart 0:0:0-0:0:0 ; ERR a byte order mark is only allowed at the start of the file at line 2 column 1 @4"###,
	),
	// Inside a double-quoted scalar a mark is content, not a mark.
	(
		"O11",
		"a: \"x\u{feff}y\"",
		r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:0:0 ; Scalar(Plain,"a") 0:0:0-0:1:1 ; Value 0:1:1-0:2:2 ; Scalar(DoubleQuoted,"x\u{feff}y") 0:3:3-0:8:10 ; BlockEnd 1:0:10-1:0:10 ; StreamEnd 1:0:10-1:0:10"###,
	),
	// Inside a single-quoted scalar a mark is content, not a mark.
	(
		"O12",
		"a: 'x\u{feff}y'",
		r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:0:0 ; Scalar(Plain,"a") 0:0:0-0:1:1 ; Value 0:1:1-0:2:2 ; Scalar(SingleQuoted,"x\u{feff}y") 0:3:3-0:8:10 ; BlockEnd 1:0:10-1:0:10 ; StreamEnd 1:0:10-1:0:10"###,
	),
	// In the middle of a plain scalar a mark is content, not a mark.
	(
		"O13",
		"a: x\u{feff}y",
		r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:0:0 ; Scalar(Plain,"a") 0:0:0-0:1:1 ; Value 0:1:1-0:2:2 ; Scalar(Plain,"x\u{feff}y") 0:3:3-0:6:8 ; BlockEnd 1:0:8-1:0:8 ; StreamEnd 1:0:8-1:0:8"###,
	),
	// After indentation inside a literal block scalar a mark is content.
	(
		"O14",
		"a: |\n  \u{feff}y",
		r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:0:0 ; Scalar(Plain,"a") 0:0:0-0:1:1 ; Value 0:1:1-0:2:2 ; Scalar(Literal,"\u{feff}y") 0:3:3-1:4:11 ; BlockEnd 2:0:11-2:0:11 ; StreamEnd 2:0:11-2:0:11"###,
	),
	// Inside a comment a mark is text of the comment.
	(
		"O15",
		"# x\u{feff}y\na: 1",
		r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 1:0:8-1:0:8 ; Key 1:0:8-1:0:8 ; Scalar(Plain,"a") 1:0:8-1:1:9 ; Value 1:1:9-1:2:10 ; Scalar(Plain,"1") 1:3:11-1:4:12 ; BlockEnd 2:0:12-2:0:12 ; StreamEnd 2:0:12-2:0:12"###,
	),
	// After indentation at column two a mark is part of the scalar.
	(
		"O16",
		"a:\n  \u{feff}b: 1",
		r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:0:0 ; Scalar(Plain,"a") 0:0:0-0:1:1 ; Value 0:1:1-0:2:2 ; BlockMappingStart 1:2:5-1:2:5 ; Key 1:2:5-1:2:5 ; Scalar(Plain,"\u{feff}b") 1:2:5-1:4:9 ; Value 1:4:9-1:5:10 ; Scalar(Plain,"1") 1:6:11-1:7:12 ; BlockEnd 2:0:12-2:0:12 ; BlockEnd 2:0:12-2:0:12 ; StreamEnd 2:0:12-2:0:12"###,
	),
	// After another character on its line a mark is part of the scalar.
	(
		"O17",
		"a: 1 \u{feff}",
		r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:0:0 ; Scalar(Plain,"a") 0:0:0-0:1:1 ; Value 0:1:1-0:2:2 ; Scalar(Plain,"1 \u{feff}") 0:3:3-0:6:8 ; BlockEnd 1:0:8-1:0:8 ; StreamEnd 1:0:8-1:0:8"###,
	),
	// A mark at column zero after a block scalar has ended is one the scanner
	// steps over, so it is refused; the library in use steps over it and counts
	// a column.
	(
		"O18",
		"a: |\n  x\n\u{feff}  y",
		r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:0:0 ; Scalar(Plain,"a") 0:0:0-0:1:1 ; Value 0:1:1-0:2:2 ; Scalar(Literal,"x\n") 0:3:3-2:0:9 ; ERR a byte order mark is only allowed at the start of the file at line 3 column 1 @9"###,
	),
	// The scanner looks for a mark once per line start, so a second mark at the
	// start of the stream is content of the plain scalar, as it is for the
	// library in use.
	(
		"O19",
		"\u{feff}\u{feff}a",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(Plain,"\u{feff}a") 0:0:3-0:2:7 ; StreamEnd 1:0:7-1:0:7"###,
	),
	// NEL is a line break for the reader: a mark after it opens line 2 and is
	// refused there, at byte 6.
	(
		"O22",
		"a: 1\u{85}\u{feff}b: 2",
		r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:0:0 ; Scalar(Plain,"a") 0:0:0-0:1:1 ; Value 0:1:1-0:2:2 ; Scalar(Plain,"1") 0:3:3-0:4:4 ; ERR a byte order mark is only allowed at the start of the file at line 2 column 1 @6"###,
	),
	// U+2028 is a line break for the reader: a mark after it opens line 2 and is
	// refused there, at byte 7.
	(
		"O23",
		"a: 1\u{2028}\u{feff}b: 2",
		r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:0:0 ; Scalar(Plain,"a") 0:0:0-0:1:1 ; Value 0:1:1-0:2:2 ; Scalar(Plain,"1") 0:3:3-0:4:4 ; ERR a byte order mark is only allowed at the start of the file at line 2 column 1 @7"###,
	),
	// U+2029 is a line break for the reader: a mark after it opens line 2 and is
	// refused there, at byte 7.
	(
		"O24",
		"a: 1\u{2029}\u{feff}b: 2",
		r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:0:0 ; Scalar(Plain,"a") 0:0:0-0:1:1 ; Value 0:1:1-0:2:2 ; Scalar(Plain,"1") 0:3:3-0:4:4 ; ERR a byte order mark is only allowed at the start of the file at line 2 column 1 @7"###,
	),
	// A plain scalar that continues on the next line keeps a mark at the start
	// of that line as text, as the library in use does; CR and LF alike.
	(
		"O28",
		"a\r\u{feff}b",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(Plain,"a \u{feff}b") 0:0:0-1:2:6 ; StreamEnd 2:0:6-2:0:6"###,
	),
	(
		"O29",
		"a\n\u{feff}b",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(Plain,"a \u{feff}b") 0:0:0-1:2:6 ; StreamEnd 2:0:6-2:0:6"###,
	),
];

#[test]
fn byte_order_marks_mean_what_the_shipped_table_says() {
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
	// The same input as O18: the library in use steps over the mark and counts
	// it as a column, so the scalar after it is at column 3.
	(
		"O20",
		"a: |\n  x\n\u{feff}  y",
		r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:0:0 ; Scalar(Plain,"a") 0:0:0-0:1:1 ; Value 0:1:1-0:2:2 ; Scalar(Literal,"x\n") 0:3:3-2:0:9 ; Scalar(Plain,"y") 2:3:14-2:4:15 ; BlockEnd 3:0:15-3:0:15 ; StreamEnd 3:0:15-3:0:15"###,
	),
	// The same input as O19: the library in use reads the second mark as the
	// content of the scalar too, after counting the first one as a column.
	(
		"O21",
		"\u{feff}\u{feff}a",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(Plain,"\u{feff}a") 0:1:3-0:3:7 ; StreamEnd 1:0:7-1:0:7"###,
	),
	// The same input as O22: the library in use steps over the mark after NEL
	// and counts it as a column.
	(
		"O25",
		"a: 1\u{85}\u{feff}b: 2",
		r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:0:0 ; Scalar(Plain,"a") 0:0:0-0:1:1 ; Value 0:1:1-0:2:2 ; Scalar(Plain,"1") 0:3:3-0:4:4 ; BlockMappingStart 1:1:9-1:1:9 ; Key 1:1:9-1:1:9 ; Scalar(Plain,"b") 1:1:9-1:2:10 ; Value 1:2:10-1:3:11 ; Scalar(Plain,"2") 1:4:12-1:5:13 ; BlockEnd 2:0:13-2:0:13 ; BlockEnd 2:0:13-2:0:13 ; StreamEnd 2:0:13-2:0:13"###,
	),
	// The same input as O23, with U+2028 before the mark.
	(
		"O26",
		"a: 1\u{2028}\u{feff}b: 2",
		r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:0:0 ; Scalar(Plain,"a") 0:0:0-0:1:1 ; Value 0:1:1-0:2:2 ; Scalar(Plain,"1") 0:3:3-0:4:4 ; BlockMappingStart 1:1:10-1:1:10 ; Key 1:1:10-1:1:10 ; Scalar(Plain,"b") 1:1:10-1:2:11 ; Value 1:2:11-1:3:12 ; Scalar(Plain,"2") 1:4:13-1:5:14 ; BlockEnd 2:0:14-2:0:14 ; BlockEnd 2:0:14-2:0:14 ; StreamEnd 2:0:14-2:0:14"###,
	),
	// The same input as O24, with U+2029 before the mark.
	(
		"O27",
		"a: 1\u{2029}\u{feff}b: 2",
		r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:0:0 ; Scalar(Plain,"a") 0:0:0-0:1:1 ; Value 0:1:1-0:2:2 ; Scalar(Plain,"1") 0:3:3-0:4:4 ; BlockMappingStart 1:1:10-1:1:10 ; Key 1:1:10-1:1:10 ; Scalar(Plain,"b") 1:1:10-1:2:11 ; Value 1:2:11-1:3:12 ; Scalar(Plain,"2") 1:4:13-1:5:14 ; BlockEnd 2:0:14-2:0:14 ; BlockEnd 2:0:14-2:0:14 ; StreamEnd 2:0:14-2:0:14"###,
	),
	// The same two inputs as O28 and O29: the library in use reads the mark as
	// text there too, so the two policies agree.
	(
		"O30",
		"a\r\u{feff}b",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(Plain,"a \u{feff}b") 0:0:0-1:2:6 ; StreamEnd 2:0:6-2:0:6"###,
	),
	(
		"O31",
		"a\n\u{feff}b",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(Plain,"a \u{feff}b") 0:0:0-1:2:6 ; StreamEnd 2:0:6-2:0:6"###,
	),
];

#[test]
fn byte_order_marks_mean_what_the_legacy_table_says() {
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

/// A second mark at the start of the stream is text: the library in use reads
/// `\u{feff}\u{feff}a` as a scalar whose text starts with U+FEFF.
#[test]
fn the_second_byte_order_mark_is_text_for_the_library_in_use() {
	let value = yaml_serde::from_str::<yaml_serde::Value>("\u{feff}\u{feff}a")
		.expect("the library in use reads the input");
	assert!(
		matches!(&value, yaml_serde::Value::String(text) if text == "\u{feff}a"),
		"{value:?}"
	);
}

/// A mark that opens the continuation line of a plain scalar is text: the
/// library in use reads `a\n\u{feff}b` as the scalar `a \u{feff}b`.
#[test]
fn a_mark_on_a_continuation_line_is_text_for_the_library_in_use() {
	let value = yaml_serde::from_str::<yaml_serde::Value>("a\n\u{feff}b")
		.expect("the library in use reads the input");
	assert!(
		matches!(&value, yaml_serde::Value::String(text) if text == "a \u{feff}b"),
		"{value:?}"
	);
}
