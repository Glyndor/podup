//! Tests of the quoted scalars of the scanner, on the rows of the quoted table,
//! on the simple key ceiling for quoted keys and on a long multi-line scalar.
//! Follows libyaml's `scanner.c`; see `yaml/LICENSE-libyaml`.

use crate::limits::Limits;
use crate::scanner::{assert_old_library_agrees, dump};

/// The rows of the table: the label, the input as a Rust literal, and what
/// `dump` gives for it with the default limits.
const TABLE: &[(&str, &str, &str)] = &[
	(
		"Q01",
		"''",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(SingleQuoted,"") 0:0:0-0:2:2 ; StreamEnd 1:0:2-1:0:2"###,
	),
	(
		"Q02",
		"\"\"",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(DoubleQuoted,"") 0:0:0-0:2:2 ; StreamEnd 1:0:2-1:0:2"###,
	),
	(
		"Q03",
		"'it''s'",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(SingleQuoted,"it's") 0:0:0-0:7:7 ; StreamEnd 1:0:7-1:0:7"###,
	),
	(
		"Q04",
		"\"a\\tb\"",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(DoubleQuoted,"a\tb") 0:0:0-0:6:6 ; StreamEnd 1:0:6-1:0:6"###,
	),
	(
		"Q05",
		"\"\\0\\a\\b\\t\\\t\\n\\v\\f\\r\\e\\ \\\"\\/\\\\\"",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(DoubleQuoted,"\0\u{7}\u{8}\t\t\n\u{b}\u{c}\r\u{1b} \"/\\") 0:0:0-0:30:30 ; StreamEnd 1:0:30-1:0:30"###,
	),
	(
		"Q06",
		"\"\\N\\_\\L\\P\"",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(DoubleQuoted,"\u{85}\u{a0}\u{2028}\u{2029}") 0:0:0-0:10:10 ; StreamEnd 1:0:10-1:0:10"###,
	),
	(
		"Q07",
		"\"\\x41\\u00e9\\U0001F600\"",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(DoubleQuoted,"Aé😀") 0:0:0-0:22:22 ; StreamEnd 1:0:22-1:0:22"###,
	),
	(
		"Q08",
		"\"a\n  b\"",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(DoubleQuoted,"a b") 0:0:0-1:4:7 ; StreamEnd 2:0:7-2:0:7"###,
	),
	(
		"Q09",
		"\"a\n\n  b\"",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(DoubleQuoted,"a\nb") 0:0:0-2:4:8 ; StreamEnd 3:0:8-3:0:8"###,
	),
	(
		"Q10",
		"\"a \n \n\n b \"",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(DoubleQuoted,"a\n\nb ") 0:0:0-3:4:11 ; StreamEnd 4:0:11-4:0:11"###,
	),
	(
		"Q11",
		"\"a \\\n  b\"",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(DoubleQuoted,"a b") 0:0:0-1:4:9 ; StreamEnd 2:0:9-2:0:9"###,
	),
	(
		"Q12",
		"\"a\\\n\n b\"",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(DoubleQuoted,"a\nb") 0:0:0-2:3:8 ; StreamEnd 3:0:8-3:0:8"###,
	),
	(
		"Q13",
		"\"a\u{2028} b\"",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(DoubleQuoted,"a\u{2028}b") 0:0:0-1:3:8 ; StreamEnd 2:0:8-2:0:8"###,
	),
	(
		"Q14",
		"\"a\u{85}b\"",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(DoubleQuoted,"a b") 0:0:0-1:2:6 ; StreamEnd 2:0:6-2:0:6"###,
	),
	(
		"Q15",
		"\"a\r\n b\"",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(DoubleQuoted,"a b") 0:0:0-1:3:7 ; StreamEnd 2:0:7-2:0:7"###,
	),
	(
		"Q16",
		"'a\n b\n\n c'",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(SingleQuoted,"a b\nc") 0:0:0-3:3:10 ; StreamEnd 4:0:10-4:0:10"###,
	),
	(
		"Q17",
		"\"a\": \"b\"\n",
		r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:0:0 ; Scalar(DoubleQuoted,"a") 0:0:0-0:3:3 ; Value 0:3:3-0:4:4 ; Scalar(DoubleQuoted,"b") 0:5:5-0:8:8 ; BlockEnd 1:0:9-1:0:9 ; StreamEnd 1:0:9-1:0:9"###,
	),
	(
		"Q18",
		"['a', \"b\"]",
		r###"StreamStart 0:0:0-0:0:0 ; FlowSequenceStart 0:0:0-0:1:1 ; Scalar(SingleQuoted,"a") 0:1:1-0:4:4 ; FlowEntry 0:4:4-0:5:5 ; Scalar(DoubleQuoted,"b") 0:6:6-0:9:9 ; FlowSequenceEnd 0:9:9-0:10:10 ; StreamEnd 1:0:10-1:0:10"###,
	),
	(
		"Q19",
		"{\"a\":'b'}",
		r###"StreamStart 0:0:0-0:0:0 ; FlowMappingStart 0:0:0-0:1:1 ; Key 0:1:1-0:1:1 ; Scalar(DoubleQuoted,"a") 0:1:1-0:4:4 ; Value 0:4:4-0:5:5 ; Scalar(SingleQuoted,"b") 0:5:5-0:8:8 ; FlowMappingEnd 0:8:8-0:9:9 ; StreamEnd 1:0:9-1:0:9"###,
	),
	(
		"Q20",
		"- \"\u{e9}\u{1f600}\"",
		r###"StreamStart 0:0:0-0:0:0 ; BlockSequenceStart 0:0:0-0:0:0 ; BlockEntry 0:0:0-0:1:1 ; Scalar(DoubleQuoted,"é😀") 0:2:2-0:6:10 ; BlockEnd 1:0:10-1:0:10 ; StreamEnd 1:0:10-1:0:10"###,
	),
	(
		"Q21",
		"\"\\ud7ff\\ue000\\U0010FFFF\"",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(DoubleQuoted,"\u{d7ff}\u{e000}\u{10ffff}") 0:0:0-0:24:24 ; StreamEnd 1:0:24-1:0:24"###,
	),
	(
		"Q22",
		"\"#x\" #y",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(DoubleQuoted,"#x") 0:0:0-0:4:4 ; StreamEnd 1:0:7-1:0:7"###,
	),
	(
		"Q23",
		"\"a\" : 'b'",
		r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:0:0 ; Scalar(DoubleQuoted,"a") 0:0:0-0:3:3 ; Value 0:4:4-0:5:5 ; Scalar(SingleQuoted,"b") 0:6:6-0:9:9 ; BlockEnd 1:0:9-1:0:9 ; StreamEnd 1:0:9-1:0:9"###,
	),
	(
		"Q24",
		"\"a\n---x\"",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(DoubleQuoted,"a ---x") 0:0:0-1:5:8 ; StreamEnd 2:0:8-2:0:8"###,
	),
	(
		"Q25",
		"\"abc",
		r###"StreamStart 0:0:0-0:0:0 ; ERR found unexpected end of stream at line 1 column 5, while scanning a quoted scalar @4"###,
	),
	(
		"Q26",
		"'abc",
		r###"StreamStart 0:0:0-0:0:0 ; ERR found unexpected end of stream at line 1 column 5, while scanning a quoted scalar @4"###,
	),
	(
		"Q27",
		"'a\n---\n'",
		r###"StreamStart 0:0:0-0:0:0 ; ERR found unexpected document indicator at line 2 column 1, while scanning a quoted scalar @3"###,
	),
	(
		"Q28",
		"\"a\n... \n\"",
		r###"StreamStart 0:0:0-0:0:0 ; ERR found unexpected document indicator at line 2 column 1, while scanning a quoted scalar @3"###,
	),
	(
		"Q29",
		"\"\\q\"",
		r###"StreamStart 0:0:0-0:0:0 ; ERR found unknown escape character at line 1 column 2, while parsing a quoted scalar @1"###,
	),
	(
		"Q30",
		"\"\\",
		r###"StreamStart 0:0:0-0:0:0 ; ERR found unknown escape character at line 1 column 2, while parsing a quoted scalar @1"###,
	),
	(
		"Q31",
		"\"\\x4g\"",
		r###"StreamStart 0:0:0-0:0:0 ; ERR did not find expected hexadecimal number at line 1 column 4, while parsing a quoted scalar @3"###,
	),
	(
		"Q32",
		"\"\\u12\"",
		r###"StreamStart 0:0:0-0:0:0 ; ERR did not find expected hexadecimal number at line 1 column 4, while parsing a quoted scalar @3"###,
	),
	(
		"Q33",
		"\"\\ud800\"",
		r###"StreamStart 0:0:0-0:0:0 ; ERR found invalid Unicode character escape code at line 1 column 4, while parsing a quoted scalar @3"###,
	),
	(
		"Q34",
		"\"\\udfff\"",
		r###"StreamStart 0:0:0-0:0:0 ; ERR found invalid Unicode character escape code at line 1 column 4, while parsing a quoted scalar @3"###,
	),
	(
		"Q35",
		"\"\\U00110000\"",
		r###"StreamStart 0:0:0-0:0:0 ; ERR found invalid Unicode character escape code at line 1 column 4, while parsing a quoted scalar @3"###,
	),
	(
		"Q36",
		"- \"a\"\n\"b\"",
		r###"StreamStart 0:0:0-0:0:0 ; BlockSequenceStart 0:0:0-0:0:0 ; BlockEntry 0:0:0-0:1:1 ; Scalar(DoubleQuoted,"a") 0:2:2-0:5:5 ; ERR could not find expected ':' at line 3 column 1, while scanning a simple key at line 2 column 1 @9"###,
	),
	(
		"Q37",
		"\"a\n b\": 'x'",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(DoubleQuoted,"a b") 0:0:0-1:3:6 ; ERR mapping values are not allowed in this context at line 2 column 4 @6"###,
	),
	(
		"Q43",
		"\"a\u{1}\"",
		r###"StreamStart 0:0:0-0:0:0 ; ERR control characters are not allowed at line 1 column 3 @2"###,
	),
];

/// The rows whose first error is checked against the library in use.
const OLD_LIBRARY_ROWS: &[&str] = &[
	"Q25", "Q26", "Q27", "Q28", "Q29", "Q30", "Q31", "Q32", "Q33", "Q34", "Q35", "Q36", "Q37",
];

#[test]
fn quoted_rows_are_read_as_the_table_says() {
	for (label, input, expected) in TABLE {
		assert_eq!(dump(input, Limits::default()), *expected, "row {label}");
	}
}

#[test]
fn errors_are_those_of_the_old_library() {
	for (label, input, _) in TABLE {
		if OLD_LIBRARY_ROWS.contains(label) {
			assert_old_library_agrees(input);
		}
	}
	assert_old_library_agrees(&format!("\"{}\": 'v'", "a".repeat(1023)));
	assert_old_library_agrees(&format!("\"{}a\": 'v'", "\u{e9}".repeat(511)));
}

#[test]
fn a_quoted_key_of_the_byte_ceiling_is_read() {
	let input = format!("\"{}\": 'v'", "a".repeat(1022));
	let expected = format!(
		r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:0:0 ; Scalar(DoubleQuoted,"{}") 0:0:0-0:1024:1024 ; Value 0:1024:1024-0:1025:1025 ; Scalar(SingleQuoted,"v") 0:1026:1026-0:1029:1029 ; BlockEnd 1:0:1029-1:0:1029 ; StreamEnd 1:0:1029-1:0:1029"###,
		"a".repeat(1022)
	);
	assert_eq!(dump(&input, Limits::default()), expected);
}

#[test]
fn a_quoted_key_one_byte_over_the_ceiling_is_refused() {
	let input = format!("\"{}\": 'v'", "a".repeat(1023));
	let expected = format!(
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(DoubleQuoted,"{}") 0:0:0-0:1025:1025 ; ERR mapping values are not allowed in this context at line 1 column 1026 @1025"###,
		"a".repeat(1023)
	);
	assert_eq!(dump(&input, Limits::default()), expected);
}

#[test]
fn a_multibyte_key_of_the_byte_ceiling_is_read() {
	let input = format!("\"{}\": 'v'", "\u{e9}".repeat(511));
	let out = dump(&input, Limits::default());
	assert!(!out.contains("ERR"), "{out}");
	assert!(out.contains("; Key 0:0:0-0:0:0 ;"), "{out}");
	assert!(out.ends_with("StreamEnd 1:0:1029-1:0:1029"), "{out}");
}

#[test]
fn a_multibyte_key_one_byte_over_the_ceiling_is_refused() {
	let input = format!("\"{}a\": 'v'", "\u{e9}".repeat(511));
	let expected = format!(
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(DoubleQuoted,"{}a") 0:0:0-0:514:1025 ; ERR mapping values are not allowed in this context at line 1 column 515 @1025"###,
		"\u{e9}".repeat(511)
	);
	assert_eq!(dump(&input, Limits::default()), expected);
}

#[test]
fn a_long_multi_line_scalar_is_read_in_one_pass() {
	let input = format!("\"{}\"", "a\n".repeat(100_000));
	let expected = format!(
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(DoubleQuoted,"{}") 0:0:0-100000:1:200002 ; StreamEnd 100001:0:200002-100001:0:200002"###,
		"a ".repeat(100_000)
	);
	assert_eq!(dump(&input, Limits::default()), expected);
}
