//! Tests of the plain scalars of the scanner, on the rows of the plain table, on
//! the simple key ceiling for plain keys and on a long plain scalar.
//! Follows libyaml's `scanner.c`; see `yaml/LICENSE-libyaml`.

use crate::limits::Limits;
use crate::scanner::{assert_old_library_agrees, dump, primed};

/// The rows of the table: the label, the input as a Rust literal, and what
/// `dump` gives for it with the default limits.
const TABLE: &[(&str, &str, &str)] = &[
	(
		"P01",
		"a",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(Plain,"a") 0:0:0-0:1:1 ; StreamEnd 1:0:1-1:0:1"###,
	),
	(
		"P02",
		"a b  c",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(Plain,"a b  c") 0:0:0-0:6:6 ; StreamEnd 1:0:6-1:0:6"###,
	),
	(
		"P03",
		"a: b",
		r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:0:0 ; Scalar(Plain,"a") 0:0:0-0:1:1 ; Value 0:1:1-0:2:2 ; Scalar(Plain,"b") 0:3:3-0:4:4 ; BlockEnd 1:0:4-1:0:4 ; StreamEnd 1:0:4-1:0:4"###,
	),
	(
		"P04",
		"a: b\n",
		r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:0:0 ; Scalar(Plain,"a") 0:0:0-0:1:1 ; Value 0:1:1-0:2:2 ; Scalar(Plain,"b") 0:3:3-0:4:4 ; BlockEnd 1:0:5-1:0:5 ; StreamEnd 1:0:5-1:0:5"###,
	),
	(
		"P05",
		"a:b",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(Plain,"a:b") 0:0:0-0:3:3 ; StreamEnd 1:0:3-1:0:3"###,
	),
	(
		"P06",
		"a #c",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(Plain,"a") 0:0:0-0:1:1 ; StreamEnd 1:0:4-1:0:4"###,
	),
	(
		"P07",
		"a#c",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(Plain,"a#c") 0:0:0-0:3:3 ; StreamEnd 1:0:3-1:0:3"###,
	),
	(
		"P08",
		"a\n b\n\n c",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(Plain,"a b\nc") 0:0:0-3:2:8 ; StreamEnd 4:0:8-4:0:8"###,
	),
	(
		"P09",
		"a\n\n\n b",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(Plain,"a\n\nb") 0:0:0-3:2:6 ; StreamEnd 4:0:6-4:0:6"###,
	),
	(
		"P10",
		"- a\n  b\n- c",
		r###"StreamStart 0:0:0-0:0:0 ; BlockSequenceStart 0:0:0-0:0:0 ; BlockEntry 0:0:0-0:1:1 ; Scalar(Plain,"a b") 0:2:2-1:3:7 ; BlockEntry 2:0:8-2:1:9 ; Scalar(Plain,"c") 2:2:10-2:3:11 ; BlockEnd 3:0:11-3:0:11 ; StreamEnd 3:0:11-3:0:11"###,
	),
	(
		"P11",
		"a:\n  b: c\n  d: e\nf: g",
		r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:0:0 ; Scalar(Plain,"a") 0:0:0-0:1:1 ; Value 0:1:1-0:2:2 ; BlockMappingStart 1:2:5-1:2:5 ; Key 1:2:5-1:2:5 ; Scalar(Plain,"b") 1:2:5-1:3:6 ; Value 1:3:6-1:4:7 ; Scalar(Plain,"c") 1:5:8-1:6:9 ; Key 2:2:12-2:2:12 ; Scalar(Plain,"d") 2:2:12-2:3:13 ; Value 2:3:13-2:4:14 ; Scalar(Plain,"e") 2:5:15-2:6:16 ; BlockEnd 3:0:17-3:0:17 ; Key 3:0:17-3:0:17 ; Scalar(Plain,"f") 3:0:17-3:1:18 ; Value 3:1:18-3:2:19 ; Scalar(Plain,"g") 3:3:20-3:4:21 ; BlockEnd 4:0:21-4:0:21 ; StreamEnd 4:0:21-4:0:21"###,
	),
	(
		"P12",
		"a:\n- b\n- c\nd: e",
		r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:0:0 ; Scalar(Plain,"a") 0:0:0-0:1:1 ; Value 0:1:1-0:2:2 ; BlockEntry 1:0:3-1:1:4 ; Scalar(Plain,"b") 1:2:5-1:3:6 ; BlockEntry 2:0:7-2:1:8 ; Scalar(Plain,"c") 2:2:9-2:3:10 ; Key 3:0:11-3:0:11 ; Scalar(Plain,"d") 3:0:11-3:1:12 ; Value 3:1:12-3:2:13 ; Scalar(Plain,"e") 3:3:14-3:4:15 ; BlockEnd 4:0:15-4:0:15 ; StreamEnd 4:0:15-4:0:15"###,
	),
	(
		"P13",
		"[a, b]",
		r###"StreamStart 0:0:0-0:0:0 ; FlowSequenceStart 0:0:0-0:1:1 ; Scalar(Plain,"a") 0:1:1-0:2:2 ; FlowEntry 0:2:2-0:3:3 ; Scalar(Plain,"b") 0:4:4-0:5:5 ; FlowSequenceEnd 0:5:5-0:6:6 ; StreamEnd 1:0:6-1:0:6"###,
	),
	(
		"P14",
		"{a: b, c: d}",
		r###"StreamStart 0:0:0-0:0:0 ; FlowMappingStart 0:0:0-0:1:1 ; Key 0:1:1-0:1:1 ; Scalar(Plain,"a") 0:1:1-0:2:2 ; Value 0:2:2-0:3:3 ; Scalar(Plain,"b") 0:4:4-0:5:5 ; FlowEntry 0:5:5-0:6:6 ; Key 0:7:7-0:7:7 ; Scalar(Plain,"c") 0:7:7-0:8:8 ; Value 0:8:8-0:9:9 ; Scalar(Plain,"d") 0:10:10-0:11:11 ; FlowMappingEnd 0:11:11-0:12:12 ; StreamEnd 1:0:12-1:0:12"###,
	),
	(
		"P15",
		"{a:1}",
		r###"StreamStart 0:0:0-0:0:0 ; FlowMappingStart 0:0:0-0:1:1 ; Scalar(Plain,"a:1") 0:1:1-0:4:4 ; FlowMappingEnd 0:4:4-0:5:5 ; StreamEnd 1:0:5-1:0:5"###,
	),
	(
		"P16",
		"[a?b, -c]",
		r###"StreamStart 0:0:0-0:0:0 ; FlowSequenceStart 0:0:0-0:1:1 ; Scalar(Plain,"a?b") 0:1:1-0:4:4 ; FlowEntry 0:4:4-0:5:5 ; Scalar(Plain,"-c") 0:6:6-0:8:8 ; FlowSequenceEnd 0:8:8-0:9:9 ; StreamEnd 1:0:9-1:0:9"###,
	),
	(
		"P17",
		"-a",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(Plain,"-a") 0:0:0-0:2:2 ; StreamEnd 1:0:2-1:0:2"###,
	),
	(
		"P18",
		"?a: :b",
		r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:0:0 ; Scalar(Plain,"?a") 0:0:0-0:2:2 ; Value 0:2:2-0:3:3 ; Scalar(Plain,":b") 0:4:4-0:6:6 ; BlockEnd 1:0:6-1:0:6 ; StreamEnd 1:0:6-1:0:6"###,
	),
	(
		"P19",
		"a?: b",
		r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:0:0 ; Scalar(Plain,"a?") 0:0:0-0:2:2 ; Value 0:2:2-0:3:3 ; Scalar(Plain,"b") 0:4:4-0:5:5 ; BlockEnd 1:0:5-1:0:5 ; StreamEnd 1:0:5-1:0:5"###,
	),
	(
		"P20",
		"a---\n---",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(Plain,"a---") 0:0:0-0:4:4 ; DocumentStart 1:0:5-1:3:8 ; StreamEnd 2:0:8-2:0:8"###,
	),
	(
		"P21",
		"a\n--- b",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(Plain,"a") 0:0:0-0:1:1 ; DocumentStart 1:0:2-1:3:5 ; Scalar(Plain,"b") 1:4:6-1:5:7 ; StreamEnd 2:0:7-2:0:7"###,
	),
	(
		"P22",
		"a\n...",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(Plain,"a") 0:0:0-0:1:1 ; DocumentEnd 1:0:2-1:3:5 ; StreamEnd 2:0:5-2:0:5"###,
	),
	(
		"P23",
		"a\u{2028}b",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(Plain,"a\u{2028}b") 0:0:0-1:1:5 ; StreamEnd 2:0:5-2:0:5"###,
	),
	(
		"P24",
		"a\u{e9}\u{1f600} z: 1",
		r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:0:0 ; Scalar(Plain,"aé😀 z") 0:0:0-0:5:9 ; Value 0:5:9-0:6:10 ; Scalar(Plain,"1") 0:7:11-0:8:12 ; BlockEnd 1:0:12-1:0:12 ; StreamEnd 1:0:12-1:0:12"###,
	),
	(
		"P25",
		"k: a\tb \t",
		r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:0:0 ; Scalar(Plain,"k") 0:0:0-0:1:1 ; Value 0:1:1-0:2:2 ; Scalar(Plain,"a\tb") 0:3:3-0:6:6 ; BlockEnd 1:0:8-1:0:8 ; StreamEnd 1:0:8-1:0:8"###,
	),
	(
		"P26",
		"[a\n b]",
		r###"StreamStart 0:0:0-0:0:0 ; FlowSequenceStart 0:0:0-0:1:1 ; Scalar(Plain,"a b") 0:1:1-1:2:5 ; FlowSequenceEnd 1:2:5-1:3:6 ; StreamEnd 2:0:6-2:0:6"###,
	),
	(
		"P27",
		"a:\n  b\n  c\nd: e",
		r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:0:0 ; Scalar(Plain,"a") 0:0:0-0:1:1 ; Value 0:1:1-0:2:2 ; Scalar(Plain,"b c") 1:2:5-2:3:10 ; Key 3:0:11-3:0:11 ; Scalar(Plain,"d") 3:0:11-3:1:12 ; Value 3:1:12-3:2:13 ; Scalar(Plain,"e") 3:3:14-3:4:15 ; BlockEnd 4:0:15-4:0:15 ; StreamEnd 4:0:15-4:0:15"###,
	),
	(
		"P28",
		"? a\n: b\n",
		r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:1:1 ; Scalar(Plain,"a") 0:2:2-0:3:3 ; Value 1:0:4-1:1:5 ; Scalar(Plain,"b") 1:2:6-1:3:7 ; BlockEnd 2:0:8-2:0:8 ; StreamEnd 2:0:8-2:0:8"###,
	),
	(
		"P29",
		"- - x\n  - y\n",
		r###"StreamStart 0:0:0-0:0:0 ; BlockSequenceStart 0:0:0-0:0:0 ; BlockEntry 0:0:0-0:1:1 ; BlockSequenceStart 0:2:2-0:2:2 ; BlockEntry 0:2:2-0:3:3 ; Scalar(Plain,"x") 0:4:4-0:5:5 ; BlockEntry 1:2:8-1:3:9 ; Scalar(Plain,"y") 1:4:10-1:5:11 ; BlockEnd 2:0:12-2:0:12 ; BlockEnd 2:0:12-2:0:12 ; StreamEnd 2:0:12-2:0:12"###,
	),
	(
		"P30",
		"[a]: b",
		r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:0:0 ; FlowSequenceStart 0:0:0-0:1:1 ; Scalar(Plain,"a") 0:1:1-0:2:2 ; FlowSequenceEnd 0:2:2-0:3:3 ; Value 0:3:3-0:4:4 ; Scalar(Plain,"b") 0:5:5-0:6:6 ; BlockEnd 1:0:6-1:0:6 ; StreamEnd 1:0:6-1:0:6"###,
	),
	(
		"P31",
		"'q': a b # c\n\"r\": [d, e]",
		r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:0:0 ; Scalar(SingleQuoted,"q") 0:0:0-0:3:3 ; Value 0:3:3-0:4:4 ; Scalar(Plain,"a b") 0:5:5-0:8:8 ; Key 1:0:13-1:0:13 ; Scalar(DoubleQuoted,"r") 1:0:13-1:3:16 ; Value 1:3:16-1:4:17 ; FlowSequenceStart 1:5:18-1:6:19 ; Scalar(Plain,"d") 1:6:19-1:7:20 ; FlowEntry 1:7:20-1:8:21 ; Scalar(Plain,"e") 1:9:22-1:10:23 ; FlowSequenceEnd 1:10:23-1:11:24 ; BlockEnd 2:0:24-2:0:24 ; StreamEnd 2:0:24-2:0:24"###,
	),
	(
		"P32",
		"a: b: c",
		r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:0:0 ; Scalar(Plain,"a") 0:0:0-0:1:1 ; Value 0:1:1-0:2:2 ; Scalar(Plain,"b") 0:3:3-0:4:4 ; ERR mapping values are not allowed in this context at line 1 column 5 @4"###,
	),
	(
		"P33",
		"{k:[x]}",
		r###"StreamStart 0:0:0-0:0:0 ; ERR found unexpected ':' at line 1 column 3, while scanning a plain scalar at line 1 column 2 @2"###,
	),
	(
		"P34",
		"[a:]b]",
		r###"StreamStart 0:0:0-0:0:0 ; ERR found unexpected ':' at line 1 column 3, while scanning a plain scalar at line 1 column 2 @2"###,
	),
	(
		"P35",
		"a: b\n\tc",
		r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:0:0 ; Scalar(Plain,"a") 0:0:0-0:1:1 ; Value 0:1:1-0:2:2 ; ERR found a tab character that violates indentation at line 2 column 1, while scanning a plain scalar at line 1 column 4 @5"###,
	),
	(
		"P36",
		"a:\n  b\n\tc",
		r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:0:0 ; Scalar(Plain,"a") 0:0:0-0:1:1 ; Value 0:1:1-0:2:2 ; ERR found a tab character that violates indentation at line 3 column 1, while scanning a plain scalar at line 2 column 3 @7"###,
	),
	(
		"P37",
		"a\nb: c",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(Plain,"a b") 0:0:0-1:1:3 ; ERR mapping values are not allowed in this context at line 2 column 2 @3"###,
	),
	(
		"P38",
		"a: 1\nb\nc: 2",
		r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:0:0 ; Scalar(Plain,"a") 0:0:0-0:1:1 ; Value 0:1:1-0:2:2 ; Scalar(Plain,"1") 0:3:3-0:4:4 ; ERR could not find expected ':' at line 3 column 1, while scanning a simple key at line 2 column 1 @7"###,
	),
	(
		"P39",
		"- a\nb: c",
		r###"StreamStart 0:0:0-0:0:0 ; BlockSequenceStart 0:0:0-0:0:0 ; BlockEntry 0:0:0-0:1:1 ; Scalar(Plain,"a") 0:2:2-0:3:3 ; Key 1:0:4-1:0:4 ; Scalar(Plain,"b") 1:0:4-1:1:5 ; Value 1:1:5-1:2:6 ; Scalar(Plain,"c") 1:3:7-1:4:8 ; BlockEnd 2:0:8-2:0:8 ; StreamEnd 2:0:8-2:0:8"###,
	),
	(
		"P40",
		"\"a\": b\n c: d",
		r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:0:0 ; Scalar(DoubleQuoted,"a") 0:0:0-0:3:3 ; Value 0:3:3-0:4:4 ; Scalar(Plain,"b c") 0:5:5-1:2:9 ; ERR mapping values are not allowed in this context at line 2 column 3 @9"###,
	),
	(
		"P41",
		"key\n: v",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(Plain,"key") 0:0:0-0:3:3 ; BlockMappingStart 1:0:4-1:0:4 ; Value 1:0:4-1:1:5 ; Scalar(Plain,"v") 1:2:6-1:3:7 ; BlockEnd 2:0:7-2:0:7 ; StreamEnd 2:0:7-2:0:7"###,
	),
	(
		"P42",
		"a: - b",
		r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:0:0 ; Scalar(Plain,"a") 0:0:0-0:1:1 ; Value 0:1:1-0:2:2 ; ERR block sequence entries are not allowed in this context at line 1 column 4 @3"###,
	),
	(
		"P43",
		"a: ? b",
		r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:0:0 ; Scalar(Plain,"a") 0:0:0-0:1:1 ; Value 0:1:1-0:2:2 ; ERR mapping keys are not allowed in this context at line 1 column 4 @3"###,
	),
];

/// The rows whose first error is checked against the library in use.
const OLD_LIBRARY_ROWS: &[&str] = &[
	"P32", "P33", "P34", "P35", "P36", "P37", "P38", "P40", "P42", "P43",
];

#[test]
fn plain_rows_are_read_as_the_table_says() {
	for (label, input, expected) in TABLE {
		assert_eq!(dump(input, Limits::default()), *expected, "row {label}");
	}
}

#[test]
fn a_key_one_byte_under_the_ceiling_is_read() {
	let out = dump(&format!("{}: 1", "a".repeat(1023)), Limits::default());
	assert!(!out.contains("ERR"), "{out}");
	assert!(out.contains("; Key 0:0:0-0:0:0 ;"), "{out}");
}

#[test]
fn a_key_of_the_byte_ceiling_is_read() {
	let input = format!("{}: 1", "a".repeat(1024));
	let expected = format!(
		r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:0:0 ; Scalar(Plain,"{}") 0:0:0-0:1024:1024 ; Value 0:1024:1024-0:1025:1025 ; Scalar(Plain,"1") 0:1026:1026-0:1027:1027 ; BlockEnd 1:0:1027-1:0:1027 ; StreamEnd 1:0:1027-1:0:1027"###,
		"a".repeat(1024)
	);
	assert_eq!(dump(&input, Limits::default()), expected);
}

#[test]
fn a_key_one_byte_over_the_ceiling_is_refused() {
	let input = format!("{}: 1", "a".repeat(1025));
	let expected = format!(
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(Plain,"{}") 0:0:0-0:1025:1025 ; ERR mapping values are not allowed in this context at line 1 column 1026 @1025"###,
		"a".repeat(1025)
	);
	assert_eq!(dump(&input, Limits::default()), expected);
}

#[test]
fn a_second_key_of_the_byte_ceiling_is_read() {
	let out = dump(&format!("a: 1\n{}: 2", "b".repeat(1024)), Limits::default());
	assert!(!out.contains("ERR"), "{out}");
	assert_eq!(out.matches("; Key ").count(), 2, "{out}");
}

#[test]
fn a_second_key_one_byte_over_the_ceiling_is_refused() {
	let out = dump(&format!("a: 1\n{}: 2", "b".repeat(1025)), Limits::default());
	let expected = r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:0:0 ; Scalar(Plain,"a") 0:0:0-0:1:1 ; Value 0:1:1-0:2:2 ; Scalar(Plain,"1") 0:3:3-0:4:4 ; ERR could not find expected ':' at line 2 column 1026, while scanning a simple key at line 2 column 1 @1030"###;
	assert_eq!(out, expected);
}

#[test]
fn a_multibyte_key_of_the_byte_ceiling_is_read() {
	let out = dump(&format!("{}: 1", "\u{e9}".repeat(512)), Limits::default());
	assert!(!out.contains("ERR"), "{out}");
	assert!(out.contains("; Key 0:0:0-0:0:0 ;"), "{out}");
}

#[test]
fn a_multibyte_key_one_byte_over_the_ceiling_is_refused() {
	let input = format!("{}a: 1", "\u{e9}".repeat(512));
	let expected = format!(
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(Plain,"{}a") 0:0:0-0:513:1025 ; ERR mapping values are not allowed in this context at line 1 column 514 @1025"###,
		"\u{e9}".repeat(512)
	);
	assert_eq!(dump(&input, Limits::default()), expected);
}

#[test]
fn a_long_plain_scalar_is_read_in_one_pass() {
	let input = "a ".repeat(500_000);
	let expected = format!(
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(Plain,"{}") 0:0:0-0:999999:999999 ; StreamEnd 1:0:1000000-1:0:1000000"###,
		"a ".repeat(499_999) + "a"
	);
	assert_eq!(dump(&input, Limits::default()), expected);
}

#[test]
fn errors_are_those_of_the_old_library() {
	for (label, input, _) in TABLE {
		if OLD_LIBRARY_ROWS.contains(label) {
			assert_old_library_agrees(input);
		}
	}
	assert_old_library_agrees(&format!("{}: 1", "a".repeat(1025)));
	assert_old_library_agrees(&format!("a: 1\n{}: 2", "b".repeat(1025)));
	assert_old_library_agrees(&format!("{}a: 1", "\u{e9}".repeat(512)));
}

/// One plain scalar read at the start of `input`, in block or flow context,
/// with or without the runs: the token as `describe` gives it, or the error
/// with its place.
fn read_one(input: &str, flow: bool, runs: bool) -> String {
	let mut scanner = primed(input, 0);
	if flow {
		scanner.flow_level = 1;
	}
	match scanner.scan_plain_scalar(runs) {
		Ok(token) => token.describe(),
		Err(error) => {
			let place = error.location().expect("a scanner error has a place");
			format!(
				"ERR {error} @{}:{}:{}",
				place.index(),
				place.line(),
				place.column()
			)
		}
	}
}

/// Check that the text reads the same with the runs as without them, in block
/// and in flow context.
fn assert_runs_agree(input: &str) {
	for flow in [false, true] {
		assert_eq!(
			read_one(input, flow, true),
			read_one(input, flow, false),
			"{input:?}, flow context: {flow}"
		);
	}
}

#[test]
fn every_printable_ascii_byte_between_two_letters_reads_the_same_with_the_runs() {
	for byte in 0x20_u8..=0x7e {
		assert_runs_agree(&format!("ab{}cd", char::from(byte)));
	}
}

/// A xorshift generator, so that the texts are the same on every run.
fn next(state: &mut u64) -> u64 {
	*state ^= *state << 13;
	*state ^= *state >> 7;
	*state ^= *state << 17;
	*state
}

#[test]
fn generated_texts_read_the_same_with_the_runs_as_without() {
	const ALPHABET: [&str; 20] = [
		"a", "-", ":", "#", "?", ",", "[", "]", "{", "}", "*", "&", "!", "'", "\"", " ", "\t",
		"\n", "\u{e9}", "\\",
	];
	let mut state: u64 = 0x9e37_79b9_7f4a_7c15;
	for _ in 0..20_000 {
		let length = next(&mut state) % 41;
		let mut text = String::new();
		for _ in 0..length {
			let pick = usize::try_from(next(&mut state) % 20).unwrap_or_default();
			text.push_str(ALPHABET.get(pick).copied().unwrap_or_default());
		}
		assert_runs_agree(&text);
	}
}

#[test]
fn a_value_with_a_two_byte_letter_between_letters_is_read_whole_with_and_without_the_runs() {
	assert_runs_agree("aéb");
	assert_eq!(
		read_one("aéb", false, true),
		r#"Scalar(Plain,"aéb") 0:0:0-0:3:4"#
	);
	assert_eq!(read_one("aéb", false, false), read_one("aéb", false, true));
	assert!(
		dump("k: aéb", Limits::default()).contains(r#"Scalar(Plain,"aéb") 0:3:3-0:6:7"#),
		"{}",
		dump("k: aéb", Limits::default()),
	);
}
