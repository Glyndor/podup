//! Tests of the anchors, the aliases and the tags of the scanner: the rows of
//! the table, the alias ceiling and the tags whose bytes are not UTF-8. Follows
//! libyaml's `scanner.c`; see `yaml/LICENSE-libyaml`.

use super::*;
use crate::limits::Limits;
use crate::scanner::{assert_old_library_agrees, dump, ScalarStyle};

/// The rows of the table: the label, the input as a Rust literal, and what
/// `dump` gives for it with the default limits. The rows of the two non-UTF-8
/// tags are not here: they are checked token by token.
const TABLE: &[(&str, &str, &str)] = &[
	(
		"T01",
		"&a x",
		r###"StreamStart 0:0:0-0:0:0 ; Anchor("a") 0:0:0-0:2:2 ; Scalar(Plain,"x") 0:3:3-0:4:4 ; StreamEnd 1:0:4-1:0:4"###,
	),
	(
		"T02",
		"*a",
		r###"StreamStart 0:0:0-0:0:0 ; Alias("a") 0:0:0-0:2:2 ; StreamEnd 1:0:2-1:0:2"###,
	),
	(
		"T03",
		"&a-_9 x",
		r###"StreamStart 0:0:0-0:0:0 ; Anchor("a-_9") 0:0:0-0:5:5 ; Scalar(Plain,"x") 0:6:6-0:7:7 ; StreamEnd 1:0:7-1:0:7"###,
	),
	(
		"T04",
		"&a [*a]",
		r###"StreamStart 0:0:0-0:0:0 ; Anchor("a") 0:0:0-0:2:2 ; FlowSequenceStart 0:3:3-0:4:4 ; Alias("a") 0:4:4-0:6:6 ; FlowSequenceEnd 0:6:6-0:7:7 ; StreamEnd 1:0:7-1:0:7"###,
	),
	(
		"T05",
		"[*a,*b]",
		r###"StreamStart 0:0:0-0:0:0 ; FlowSequenceStart 0:0:0-0:1:1 ; Alias("a") 0:1:1-0:3:3 ; FlowEntry 0:3:3-0:4:4 ; Alias("b") 0:4:4-0:6:6 ; FlowSequenceEnd 0:6:6-0:7:7 ; StreamEnd 1:0:7-1:0:7"###,
	),
	(
		"T06",
		"{&a x: *a}",
		r###"StreamStart 0:0:0-0:0:0 ; FlowMappingStart 0:0:0-0:1:1 ; Key 0:1:1-0:1:1 ; Anchor("a") 0:1:1-0:3:3 ; Scalar(Plain,"x") 0:4:4-0:5:5 ; Value 0:5:5-0:6:6 ; Alias("a") 0:7:7-0:9:9 ; FlowMappingEnd 0:9:9-0:10:10 ; StreamEnd 1:0:10-1:0:10"###,
	),
	(
		"T07",
		"&x : y",
		r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:0:0 ; Anchor("x") 0:0:0-0:2:2 ; Value 0:3:3-0:4:4 ; Scalar(Plain,"y") 0:5:5-0:6:6 ; BlockEnd 1:0:6-1:0:6 ; StreamEnd 1:0:6-1:0:6"###,
	),
	(
		"T08",
		"!t x",
		r###"StreamStart 0:0:0-0:0:0 ; Tag("!","t") 0:0:0-0:2:2 ; Scalar(Plain,"x") 0:3:3-0:4:4 ; StreamEnd 1:0:4-1:0:4"###,
	),
	(
		"T09",
		"!!str x",
		r###"StreamStart 0:0:0-0:0:0 ; Tag("!!","str") 0:0:0-0:5:5 ; Scalar(Plain,"x") 0:6:6-0:7:7 ; StreamEnd 1:0:7-1:0:7"###,
	),
	(
		"T10",
		"! x",
		r###"StreamStart 0:0:0-0:0:0 ; Tag("","!") 0:0:0-0:1:1 ; Scalar(Plain,"x") 0:2:2-0:3:3 ; StreamEnd 1:0:3-1:0:3"###,
	),
	(
		"T11",
		"!<tag:x> y",
		r###"StreamStart 0:0:0-0:0:0 ; Tag("","tag:x") 0:0:0-0:8:8 ; Scalar(Plain,"y") 0:9:9-0:10:10 ; StreamEnd 1:0:10-1:0:10"###,
	),
	(
		"T12",
		"!<a,[b]> y",
		r###"StreamStart 0:0:0-0:0:0 ; Tag("","a,[b]") 0:0:0-0:8:8 ; Scalar(Plain,"y") 0:9:9-0:10:10 ; StreamEnd 1:0:10-1:0:10"###,
	),
	(
		"T13",
		"!e!t x",
		r###"StreamStart 0:0:0-0:0:0 ; Tag("!e!","t") 0:0:0-0:4:4 ; Scalar(Plain,"x") 0:5:5-0:6:6 ; StreamEnd 1:0:6-1:0:6"###,
	),
	(
		"T14",
		"!a.b%21 x",
		r###"StreamStart 0:0:0-0:0:0 ; Tag("!","a.b!") 0:0:0-0:7:7 ; Scalar(Plain,"x") 0:8:8-0:9:9 ; StreamEnd 1:0:9-1:0:9"###,
	),
	(
		"T15",
		"[!t,a]",
		r###"StreamStart 0:0:0-0:0:0 ; FlowSequenceStart 0:0:0-0:1:1 ; Tag("!","t") 0:1:1-0:3:3 ; FlowEntry 0:3:3-0:4:4 ; Scalar(Plain,"a") 0:4:4-0:5:5 ; FlowSequenceEnd 0:5:5-0:6:6 ; StreamEnd 1:0:6-1:0:6"###,
	),
	(
		"T16",
		"[!!str , !u]",
		r###"StreamStart 0:0:0-0:0:0 ; ERR did not find expected whitespace or line break at line 1 column 12, while scanning a tag at line 1 column 10 @11"###,
	),
	(
		"T17",
		"- &a !t x\n- *a",
		r###"StreamStart 0:0:0-0:0:0 ; BlockSequenceStart 0:0:0-0:0:0 ; BlockEntry 0:0:0-0:1:1 ; Anchor("a") 0:2:2-0:4:4 ; Tag("!","t") 0:5:5-0:7:7 ; Scalar(Plain,"x") 0:8:8-0:9:9 ; BlockEntry 1:0:10-1:1:11 ; Alias("a") 1:2:12-1:4:14 ; BlockEnd 2:0:14-2:0:14 ; StreamEnd 2:0:14-2:0:14"###,
	),
	(
		"T18",
		"!t\nx",
		r###"StreamStart 0:0:0-0:0:0 ; Tag("!","t") 0:0:0-0:2:2 ; Scalar(Plain,"x") 1:0:3-1:1:4 ; StreamEnd 2:0:4-2:0:4"###,
	),
	(
		"T19",
		"!%C3%A9 x",
		r###"StreamStart 0:0:0-0:0:0 ; Tag("!","é") 0:0:0-0:7:7 ; Scalar(Plain,"x") 0:8:8-0:9:9 ; StreamEnd 1:0:9-1:0:9"###,
	),
	(
		"T20",
		"!a*'()~;/?:@&=+$._- x",
		r###"StreamStart 0:0:0-0:0:0 ; Tag("!","a*'()~;/?:@&=+$._-") 0:0:0-0:19:19 ; Scalar(Plain,"x") 0:20:20-0:21:21 ; StreamEnd 1:0:21-1:0:21"###,
	),
	(
		"T21",
		"&",
		r###"StreamStart 0:0:0-0:0:0 ; ERR did not find expected alphabetic or numeric character at line 1 column 2, while scanning an anchor @1"###,
	),
	(
		"T22",
		"* x",
		r###"StreamStart 0:0:0-0:0:0 ; ERR did not find expected alphabetic or numeric character at line 1 column 2, while scanning an alias @1"###,
	),
	(
		"T23",
		"&a.b x",
		r###"StreamStart 0:0:0-0:0:0 ; ERR did not find expected alphabetic or numeric character at line 1 column 3, while scanning an anchor @2"###,
	),
	(
		"T24",
		"*a[",
		r###"StreamStart 0:0:0-0:0:0 ; ERR did not find expected alphabetic or numeric character at line 1 column 3, while scanning an alias @2"###,
	),
	(
		"T25",
		"&a{",
		r###"StreamStart 0:0:0-0:0:0 ; ERR did not find expected alphabetic or numeric character at line 1 column 3, while scanning an anchor @2"###,
	),
	(
		"T26",
		"!<x y",
		r###"StreamStart 0:0:0-0:0:0 ; ERR did not find the expected '>' at line 1 column 4, while scanning a tag @3"###,
	),
	(
		"T27",
		"!<> x",
		r###"StreamStart 0:0:0-0:0:0 ; ERR did not find expected tag URI at line 1 column 3, while parsing a tag @2"###,
	),
	(
		"T28",
		"!<x",
		r###"StreamStart 0:0:0-0:0:0 ; ERR did not find the expected '>' at line 1 column 4, while scanning a tag @3"###,
	),
	(
		"T29",
		"!!",
		r###"StreamStart 0:0:0-0:0:0 ; ERR did not find expected tag URI at line 1 column 3, while parsing a tag @2"###,
	),
	(
		"T30",
		"!! x",
		r###"StreamStart 0:0:0-0:0:0 ; ERR did not find expected tag URI at line 1 column 3, while parsing a tag @2"###,
	),
	(
		"T31",
		"!a,b x",
		r###"StreamStart 0:0:0-0:0:0 ; ERR did not find expected whitespace or line break at line 1 column 3, while scanning a tag @2"###,
	),
	(
		"T32",
		"!a%4 x",
		r###"StreamStart 0:0:0-0:0:0 ; ERR did not find URI escaped octet at line 1 column 3, while parsing a tag @2"###,
	),
	(
		"T33",
		"!a%80 x",
		r###"StreamStart 0:0:0-0:0:0 ; ERR found an incorrect leading UTF-8 octet at line 1 column 3, while parsing a tag @2"###,
	),
	(
		"T34",
		"!a%C3%41 x",
		r###"StreamStart 0:0:0-0:0:0 ; ERR found an incorrect trailing UTF-8 octet at line 1 column 6, while parsing a tag @5"###,
	),
	(
		"T35",
		"!<%F8> x",
		r###"StreamStart 0:0:0-0:0:0 ; ERR found an incorrect leading UTF-8 octet at line 1 column 3, while parsing a tag @2"###,
	),
	(
		"T36",
		"!a{ x",
		r###"StreamStart 0:0:0-0:0:0 ; ERR did not find expected whitespace or line break at line 1 column 3, while scanning a tag @2"###,
	),
	(
		"T37",
		"!a!b! x",
		r###"StreamStart 0:0:0-0:0:0 ; Tag("!a!","b!") 0:0:0-0:5:5 ; Scalar(Plain,"x") 0:6:6-0:7:7 ; StreamEnd 1:0:7-1:0:7"###,
	),
	(
		"T40",
		"!a%00b x",
		r###"StreamStart 0:0:0-0:0:0 ; Tag("!","a") 0:0:0-0:6:6 ; Scalar(Plain,"x") 0:7:7-0:8:8 ; StreamEnd 1:0:8-1:0:8"###,
	),
	(
		"T41",
		"!%00 x",
		r###"StreamStart 0:0:0-0:0:0 ; Tag("","!") 0:0:0-0:4:4 ; Scalar(Plain,"x") 0:5:5-0:6:6 ; StreamEnd 1:0:6-1:0:6"###,
	),
	(
		"T42",
		"!a%00 x",
		r###"StreamStart 0:0:0-0:0:0 ; Tag("!","a") 0:0:0-0:5:5 ; Scalar(Plain,"x") 0:6:6-0:7:7 ; StreamEnd 1:0:7-1:0:7"###,
	),
];

/// The row of the table that is read as an error, and the rows the old library
/// answers with the same error.
fn is_error_row(label: &str) -> bool {
	let number = label.trim_start_matches('T').parse::<usize>().unwrap_or(0);
	number == 16 || (21..=36).contains(&number)
}

/// A mark on the first line, at the column and the byte given.
fn mark(at: usize) -> Mark {
	Mark {
		index: at,
		line: 0,
		column: at,
	}
}

/// The next token of `scanner`, which must have one.
fn next(scanner: &mut Scanner<'_>) -> Token {
	match scanner.next_token() {
		Ok(Some(token)) => token,
		_ => panic!("a token was expected"),
	}
}

#[test]
fn tag_rows_are_read_as_the_table_says() {
	for (label, input, expected) in TABLE {
		assert_eq!(dump(input, Limits::default()), *expected, "row {label}");
	}
}

#[test]
fn errors_are_those_of_the_old_library() {
	for (label, input, _) in TABLE {
		if is_error_row(label) {
			assert_old_library_agrees(input);
		}
	}
}

#[test]
fn non_utf8_tags_keep_their_bytes() {
	let cases: [(&str, &[u8], usize); 2] = [
		("!<%C0%AF> x", &[0xC0, 0xAF], 9),
		("!<%ED%A0%80> x", &[0xED, 0xA0, 0x80], 12),
	];
	for (input, bytes, tag_end) in cases {
		assert!(
			yaml_serde::from_str::<yaml_serde::Value>(input).is_ok(),
			"the library reads {input:?}"
		);
		let mut scanner = Scanner::new(input, Limits::default());
		let _stream_start = next(&mut scanner);
		let tag = next(&mut scanner);
		let expected_tag = Token::new(
			TokenKind::Tag {
				handle: String::new(),
				suffix: bytes.to_vec(),
			},
			mark(0),
			mark(tag_end),
		);
		assert_eq!(tag, expected_tag, "{input:?}");
		let at = tag_end.saturating_add(1);
		let scalar = next(&mut scanner);
		let expected_scalar = Token::new(
			TokenKind::Scalar {
				value: "x".to_owned(),
				style: ScalarStyle::Plain,
			},
			mark(at),
			mark(at.saturating_add(1)),
		);
		assert_eq!(scalar, expected_scalar, "{input:?}");
	}
}

/// A flow sequence of `count` aliases, `*a` each.
fn aliases(count: usize) -> String {
	format!("[{}]", vec!["*a"; count].join(","))
}

#[test]
fn aliases_up_to_the_compose_ceiling_are_read() {
	for count in [999, 1000] {
		let out = dump(&aliases(count), Limits::compose());
		assert!(!out.contains("ERR"), "{count}: {out}");
	}
}

#[test]
fn an_alias_over_the_compose_ceiling_is_refused() {
	let out = dump(&aliases(1001), Limits::compose());
	assert_eq!(
		out.rsplit(" ; ").next(),
		Some("ERR alias limit exceeded at line 1 column 3002 @3001"),
		"{out}"
	);
}

#[test]
fn aliases_are_not_limited_by_default() {
	let out = dump(&aliases(1001), Limits::default());
	assert!(!out.contains("ERR"), "{out}");
}

#[test]
fn anchors_are_not_counted_against_the_alias_ceiling() {
	let input = format!("[{}]", vec!["&a x"; 1001].join(","));
	let out = dump(&input, Limits::compose());
	assert!(!out.contains("ERR"), "{out}");
}
