//! Tests of the block scalars of the scanner, on the rows of the block table, on
//! the indentation and blank-line edges, and against the old library for the
//! errors. Follows libyaml's `scanner.c`; see `yaml/LICENSE-libyaml`.

use crate::limits::Limits;
use crate::scanner::{assert_old_library_agrees, dump};

/// The rows of the table: the label, the input as a Rust literal, and what
/// `dump` gives for it with the default limits.
const TABLE: &[(&str, &str, &str)] = &[
	(
		"B01",
		"|\n  a\n",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(Literal,"a\n") 0:0:0-2:0:6 ; StreamEnd 2:0:6-2:0:6"###,
	),
	(
		"B02",
		"|\n a\n b\n",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(Literal,"a\nb\n") 0:0:0-3:0:8 ; StreamEnd 3:0:8-3:0:8"###,
	),
	(
		"B03",
		">\n a\n b\n",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(Folded,"a b\n") 0:0:0-3:0:8 ; StreamEnd 3:0:8-3:0:8"###,
	),
	(
		"B04",
		">\n a\n\n b\n",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(Folded,"a\nb\n") 0:0:0-4:0:9 ; StreamEnd 4:0:9-4:0:9"###,
	),
	(
		"B05",
		">\n a\n  b\n c\n",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(Folded,"a\n b\nc\n") 0:0:0-4:0:12 ; StreamEnd 4:0:12-4:0:12"###,
	),
	(
		"B06",
		"|-\n a\n\n",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(Literal,"a") 0:0:0-3:0:7 ; StreamEnd 3:0:7-3:0:7"###,
	),
	(
		"B07",
		"|+\n a\n\n",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(Literal,"a\n\n") 0:0:0-3:0:7 ; StreamEnd 3:0:7-3:0:7"###,
	),
	(
		"B08",
		">-\n a\n\n",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(Folded,"a") 0:0:0-3:0:7 ; StreamEnd 3:0:7-3:0:7"###,
	),
	(
		"B09",
		">+\n a\n\n",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(Folded,"a\n\n") 0:0:0-3:0:7 ; StreamEnd 3:0:7-3:0:7"###,
	),
	(
		"B10",
		"|2\n   a\n",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(Literal," a\n") 0:0:0-2:0:8 ; StreamEnd 2:0:8-2:0:8"###,
	),
	(
		"B11",
		"|2-\n  a\n",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(Literal,"a") 0:0:0-2:0:8 ; StreamEnd 2:0:8-2:0:8"###,
	),
	(
		"B12",
		"|-2\n  a\n",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(Literal,"a") 0:0:0-2:0:8 ; StreamEnd 2:0:8-2:0:8"###,
	),
	(
		"B13",
		"|9\n          a\n",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(Literal," a\n") 0:0:0-2:0:15 ; StreamEnd 2:0:15-2:0:15"###,
	),
	(
		"B14",
		">1+\n  a\n",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(Folded," a\n") 0:0:0-2:0:8 ; StreamEnd 2:0:8-2:0:8"###,
	),
	(
		"B15",
		"| # c\n a\n",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(Literal,"a\n") 0:0:0-2:0:9 ; StreamEnd 2:0:9-2:0:9"###,
	),
	(
		"B16",
		"|\n",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(Literal,"") 0:0:0-1:0:2 ; StreamEnd 1:0:2-1:0:2"###,
	),
	(
		"B17",
		"|",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(Literal,"") 0:0:0-0:1:1 ; StreamEnd 1:0:1-1:0:1"###,
	),
	(
		"B18",
		">\n\n\n a\n",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(Folded,"\n\na\n") 0:0:0-4:0:7 ; StreamEnd 4:0:7-4:0:7"###,
	),
	(
		"B19",
		"\"k\": |\n  x\n\"m\": 'y'",
		r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:0:0 ; Scalar(DoubleQuoted,"k") 0:0:0-0:3:3 ; Value 0:3:3-0:4:4 ; Scalar(Literal,"x\n") 0:5:5-2:0:11 ; Key 2:0:11-2:0:11 ; Scalar(DoubleQuoted,"m") 2:0:11-2:3:14 ; Value 2:3:14-2:4:15 ; Scalar(SingleQuoted,"y") 2:5:16-2:8:19 ; BlockEnd 3:0:19-3:0:19 ; StreamEnd 3:0:19-3:0:19"###,
	),
	(
		"B20",
		"- |\n a\n- >\n b\n",
		r###"StreamStart 0:0:0-0:0:0 ; BlockSequenceStart 0:0:0-0:0:0 ; BlockEntry 0:0:0-0:1:1 ; Scalar(Literal,"a\n") 0:2:2-2:0:7 ; BlockEntry 2:0:7-2:1:8 ; Scalar(Folded,"b\n") 2:2:9-4:0:14 ; BlockEnd 4:0:14-4:0:14 ; StreamEnd 4:0:14-4:0:14"###,
	),
	(
		"B21",
		"\"k\":\n  \"j\": |\n    x\n  \"l\": ''\n",
		r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:0:0 ; Scalar(DoubleQuoted,"k") 0:0:0-0:3:3 ; Value 0:3:3-0:4:4 ; BlockMappingStart 1:2:7-1:2:7 ; Key 1:2:7-1:2:7 ; Scalar(DoubleQuoted,"j") 1:2:7-1:5:10 ; Value 1:5:10-1:6:11 ; Scalar(Literal,"x\n") 1:7:12-3:0:20 ; Key 3:2:22-3:2:22 ; Scalar(DoubleQuoted,"l") 3:2:22-3:5:25 ; Value 3:5:25-3:6:26 ; Scalar(SingleQuoted,"") 3:7:27-3:9:29 ; BlockEnd 4:0:30-4:0:30 ; BlockEnd 4:0:30-4:0:30 ; StreamEnd 4:0:30-4:0:30"###,
	),
	(
		"B22",
		"|\r\n a\r\n b\r\n",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(Literal,"a\nb\n") 0:0:0-3:0:11 ; StreamEnd 3:0:11-3:0:11"###,
	),
	(
		"B23",
		">\n a\u{2028} b\n",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(Folded,"a\u{2028}b\n") 0:0:0-3:0:10 ; StreamEnd 3:0:10-3:0:10"###,
	),
	(
		"B24",
		"|\n a\u{85} b",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(Literal,"a\nb") 0:0:0-2:2:8 ; StreamEnd 3:0:8-3:0:8"###,
	),
	(
		"B25",
		">\n \ta\n b\n",
		r###"StreamStart 0:0:0-0:0:0 ; ERR found a tab character where an indentation space is expected at line 2 column 2, while scanning a block scalar @3"###,
	),
	(
		"B26",
		"|\n  a\n ''\n",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(Literal,"a\n") 0:0:0-2:0:6 ; Scalar(SingleQuoted,"") 2:1:7-2:3:9 ; StreamEnd 3:0:10-3:0:10"###,
	),
	(
		"B27",
		"--- |\n a\n...\n",
		r###"StreamStart 0:0:0-0:0:0 ; DocumentStart 0:0:0-0:3:3 ; Scalar(Literal,"a\n") 0:4:4-2:0:9 ; DocumentEnd 2:0:9-2:3:12 ; StreamEnd 3:0:13-3:0:13"###,
	),
	(
		"B28",
		"|0\n",
		r###"StreamStart 0:0:0-0:0:0 ; ERR found an indentation indicator equal to 0 at line 1 column 2, while scanning a block scalar @1"###,
	),
	(
		"B29",
		"|+0\n",
		r###"StreamStart 0:0:0-0:0:0 ; ERR found an indentation indicator equal to 0 at line 1 column 3, while scanning a block scalar @2"###,
	),
	(
		"B30",
		"|x\n",
		r###"StreamStart 0:0:0-0:0:0 ; ERR did not find expected comment or line break at line 1 column 2, while scanning a block scalar @1"###,
	),
	(
		"B31",
		"|10\n",
		r###"StreamStart 0:0:0-0:0:0 ; ERR did not find expected comment or line break at line 1 column 3, while scanning a block scalar @2"###,
	),
	(
		"B32",
		"|\n\ta",
		r###"StreamStart 0:0:0-0:0:0 ; ERR found a tab character where an indentation space is expected at line 2 column 1, while scanning a block scalar @2"###,
	),
	(
		"B33",
		"|\n  \n\ta\n",
		r###"StreamStart 0:0:0-0:0:0 ; ERR found a tab character where an indentation space is expected at line 3 column 1, while scanning a block scalar @5"###,
	),
	(
		"B37",
		"a:\n  b: |1\n     x\n",
		r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:0:0 ; Scalar(Plain,"a") 0:0:0-0:1:1 ; Value 0:1:1-0:2:2 ; BlockMappingStart 1:2:5-1:2:5 ; Key 1:2:5-1:2:5 ; Scalar(Plain,"b") 1:2:5-1:3:6 ; Value 1:3:6-1:4:7 ; Scalar(Literal,"  x\n") 1:5:8-3:0:18 ; BlockEnd 3:0:18-3:0:18 ; BlockEnd 3:0:18-3:0:18 ; StreamEnd 3:0:18-3:0:18"###,
	),
	(
		"B38",
		"a:\n  b: |2\n    x\n   y\n",
		r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:0:0 ; Scalar(Plain,"a") 0:0:0-0:1:1 ; Value 0:1:1-0:2:2 ; BlockMappingStart 1:2:5-1:2:5 ; Key 1:2:5-1:2:5 ; Scalar(Plain,"b") 1:2:5-1:3:6 ; Value 1:3:6-1:4:7 ; Scalar(Literal,"x\n") 1:5:8-3:0:17 ; Scalar(Plain,"y") 3:3:20-3:4:21 ; BlockEnd 4:0:22-4:0:22 ; BlockEnd 4:0:22-4:0:22 ; StreamEnd 4:0:22-4:0:22"###,
	),
];

/// The rows of the table whose errors the old library gives as well.
const OLD_LIBRARY_ROWS: &[&str] = &["B25", "B28", "B29", "B30", "B31", "B32", "B33"];

#[test]
fn block_rows_are_read_as_the_table_says() {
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
}

#[test]
fn an_indentation_indicator_of_one_keeps_the_leading_space() {
	assert_eq!(
		dump("|1\n  a\n", Limits::default()),
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(Literal," a\n") 0:0:0-2:0:7 ; StreamEnd 2:0:7-2:0:7"###
	);
}

#[test]
fn a_very_deep_indentation_is_read_in_one_pass() {
	let input = format!("|\n{}a\n", " ".repeat(1_000_000));
	let expected = r###"StreamStart 0:0:0-0:0:0 ; Scalar(Literal,"a\n") 0:0:0-2:0:1000004 ; StreamEnd 2:0:1000004-2:0:1000004"###;
	assert_eq!(dump(&input, Limits::default()), expected);
}

#[test]
fn many_blank_lines_before_the_content_are_read_in_one_pass() {
	let input = format!("|\n{} a\n", "\n".repeat(100_000));
	let expected = format!(
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(Literal,"{}a\n") 0:0:0-100002:0:100005 ; StreamEnd 100002:0:100005-100002:0:100005"###,
		"\\n".repeat(100_000)
	);
	assert_eq!(dump(&input, Limits::default()), expected);
}
