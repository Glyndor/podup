//! Tests of the flow collections of the scanner, on the rows of the flow table,
//! on the flow nesting limit and on a long run of brackets. Follows libyaml's
//! `scanner.c`; see `yaml/LICENSE-libyaml`.

use super::*;
use crate::limits::Limits;
use crate::scanner::{assert_old_library_agrees, dump};

/// The rows of the table: the label, the input as a Rust literal, and what
/// `dump` gives for it with the default limits.
const TABLE: &[(&str, &str, &str)] = &[
	(
		"F01",
		"[]",
		r###"StreamStart 0:0:0-0:0:0 ; FlowSequenceStart 0:0:0-0:1:1 ; FlowSequenceEnd 0:1:1-0:2:2 ; StreamEnd 1:0:2-1:0:2"###,
	),
	(
		"F02",
		"{}",
		r###"StreamStart 0:0:0-0:0:0 ; FlowMappingStart 0:0:0-0:1:1 ; FlowMappingEnd 0:1:1-0:2:2 ; StreamEnd 1:0:2-1:0:2"###,
	),
	(
		"F03",
		"[[]]",
		r###"StreamStart 0:0:0-0:0:0 ; FlowSequenceStart 0:0:0-0:1:1 ; FlowSequenceStart 0:1:1-0:2:2 ; FlowSequenceEnd 0:2:2-0:3:3 ; FlowSequenceEnd 0:3:3-0:4:4 ; StreamEnd 1:0:4-1:0:4"###,
	),
	(
		"F04",
		"{[]}",
		r###"StreamStart 0:0:0-0:0:0 ; FlowMappingStart 0:0:0-0:1:1 ; FlowSequenceStart 0:1:1-0:2:2 ; FlowSequenceEnd 0:2:2-0:3:3 ; FlowMappingEnd 0:3:3-0:4:4 ; StreamEnd 1:0:4-1:0:4"###,
	),
	(
		"F05",
		"[,]",
		r###"StreamStart 0:0:0-0:0:0 ; FlowSequenceStart 0:0:0-0:1:1 ; FlowEntry 0:1:1-0:2:2 ; FlowSequenceEnd 0:2:2-0:3:3 ; StreamEnd 1:0:3-1:0:3"###,
	),
	(
		"F06",
		"{,}",
		r###"StreamStart 0:0:0-0:0:0 ; FlowMappingStart 0:0:0-0:1:1 ; FlowEntry 0:1:1-0:2:2 ; FlowMappingEnd 0:2:2-0:3:3 ; StreamEnd 1:0:3-1:0:3"###,
	),
	(
		"F07",
		"[ ]\n",
		r###"StreamStart 0:0:0-0:0:0 ; FlowSequenceStart 0:0:0-0:1:1 ; FlowSequenceEnd 0:2:2-0:3:3 ; StreamEnd 1:0:4-1:0:4"###,
	),
	(
		"F08",
		"]",
		r###"StreamStart 0:0:0-0:0:0 ; FlowSequenceEnd 0:0:0-0:1:1 ; StreamEnd 1:0:1-1:0:1"###,
	),
	(
		"F09",
		"}",
		r###"StreamStart 0:0:0-0:0:0 ; FlowMappingEnd 0:0:0-0:1:1 ; StreamEnd 1:0:1-1:0:1"###,
	),
	(
		"F10",
		"[",
		r###"StreamStart 0:0:0-0:0:0 ; FlowSequenceStart 0:0:0-0:1:1 ; StreamEnd 1:0:1-1:0:1"###,
	),
	(
		"F11",
		"{[",
		r###"StreamStart 0:0:0-0:0:0 ; FlowMappingStart 0:0:0-0:1:1 ; FlowSequenceStart 0:1:1-0:2:2 ; StreamEnd 1:0:2-1:0:2"###,
	),
	(
		"F12",
		"[\n]",
		r###"StreamStart 0:0:0-0:0:0 ; FlowSequenceStart 0:0:0-0:1:1 ; FlowSequenceEnd 1:0:2-1:1:3 ; StreamEnd 2:0:3-2:0:3"###,
	),
	(
		"F13",
		"- []",
		r###"StreamStart 0:0:0-0:0:0 ; BlockSequenceStart 0:0:0-0:0:0 ; BlockEntry 0:0:0-0:1:1 ; FlowSequenceStart 0:2:2-0:3:3 ; FlowSequenceEnd 0:3:3-0:4:4 ; BlockEnd 1:0:4-1:0:4 ; StreamEnd 1:0:4-1:0:4"###,
	),
	(
		"F14",
		"- {}\n- []",
		r###"StreamStart 0:0:0-0:0:0 ; BlockSequenceStart 0:0:0-0:0:0 ; BlockEntry 0:0:0-0:1:1 ; FlowMappingStart 0:2:2-0:3:3 ; FlowMappingEnd 0:3:3-0:4:4 ; BlockEntry 1:0:5-1:1:6 ; FlowSequenceStart 1:2:7-1:3:8 ; FlowSequenceEnd 1:3:8-1:4:9 ; BlockEnd 2:0:9-2:0:9 ; StreamEnd 2:0:9-2:0:9"###,
	),
	(
		"F15",
		"[? ]",
		r###"StreamStart 0:0:0-0:0:0 ; FlowSequenceStart 0:0:0-0:1:1 ; Key 0:1:1-0:2:2 ; FlowSequenceEnd 0:3:3-0:4:4 ; StreamEnd 1:0:4-1:0:4"###,
	),
	(
		"F16",
		"{? : }",
		r###"StreamStart 0:0:0-0:0:0 ; FlowMappingStart 0:0:0-0:1:1 ; Key 0:1:1-0:2:2 ; Value 0:3:3-0:4:4 ; FlowMappingEnd 0:5:5-0:6:6 ; StreamEnd 1:0:6-1:0:6"###,
	),
	(
		"F17",
		"[: ]",
		r###"StreamStart 0:0:0-0:0:0 ; FlowSequenceStart 0:0:0-0:1:1 ; Value 0:1:1-0:2:2 ; FlowSequenceEnd 0:3:3-0:4:4 ; StreamEnd 1:0:4-1:0:4"###,
	),
	(
		"F18",
		"[- ]",
		r###"StreamStart 0:0:0-0:0:0 ; FlowSequenceStart 0:0:0-0:1:1 ; BlockEntry 0:1:1-0:2:2 ; FlowSequenceEnd 0:3:3-0:4:4 ; StreamEnd 1:0:4-1:0:4"###,
	),
	(
		"F19",
		"[# c\n]",
		r###"StreamStart 0:0:0-0:0:0 ; FlowSequenceStart 0:0:0-0:1:1 ; FlowSequenceEnd 1:0:5-1:1:6 ; StreamEnd 2:0:6-2:0:6"###,
	),
	(
		"F20",
		"[\t]",
		r###"StreamStart 0:0:0-0:0:0 ; FlowSequenceStart 0:0:0-0:1:1 ; FlowSequenceEnd 0:2:2-0:3:3 ; StreamEnd 1:0:3-1:0:3"###,
	),
	(
		"F21",
		"---\n[]\n...",
		r###"StreamStart 0:0:0-0:0:0 ; DocumentStart 0:0:0-0:3:3 ; FlowSequenceStart 1:0:4-1:1:5 ; FlowSequenceEnd 1:1:5-1:2:6 ; DocumentEnd 2:0:7-2:3:10 ; StreamEnd 3:0:10-3:0:10"###,
	),
	(
		"F22",
		"[] : ",
		r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:0:0 ; FlowSequenceStart 0:0:0-0:1:1 ; FlowSequenceEnd 0:1:1-0:2:2 ; Value 0:3:3-0:4:4 ; BlockEnd 1:0:5-1:0:5 ; StreamEnd 1:0:5-1:0:5"###,
	),
	(
		"E01",
		"[] - ",
		r###"StreamStart 0:0:0-0:0:0 ; ERR block sequence entries are not allowed in this context at line 1 column 4 @3"###,
	),
	(
		"E02",
		"[] ? ",
		r###"StreamStart 0:0:0-0:0:0 ; ERR mapping keys are not allowed in this context at line 1 column 4 @3"###,
	),
	(
		"E03",
		"[]: : ",
		r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:0:0 ; FlowSequenceStart 0:0:0-0:1:1 ; FlowSequenceEnd 0:1:1-0:2:2 ; Value 0:2:2-0:3:3 ; ERR mapping values are not allowed in this context at line 1 column 5 @4"###,
	),
	(
		"E04",
		"? \n[]\n",
		r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:1:1 ; ERR could not find expected ':' at line 3 column 1, while scanning a simple key at line 2 column 1 @6"###,
	),
	(
		"E05",
		"? \n[]",
		r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:1:1 ; ERR could not find expected ':' at line 3 column 1, while scanning a simple key at line 2 column 1 @5"###,
	),
	(
		"E06",
		"[|]",
		r###"StreamStart 0:0:0-0:0:0 ; ERR found character that cannot start any token at line 1 column 2, while scanning for the next token @1"###,
	),
	(
		"E07",
		"[>",
		r###"StreamStart 0:0:0-0:0:0 ; ERR found character that cannot start any token at line 1 column 2, while scanning for the next token @1"###,
	),
	(
		"E08",
		"[\n  ]\n- ",
		r###"StreamStart 0:0:0-0:0:0 ; FlowSequenceStart 0:0:0-0:1:1 ; FlowSequenceEnd 1:2:4-1:3:5 ; BlockSequenceStart 2:0:6-2:0:6 ; BlockEntry 2:0:6-2:1:7 ; BlockEnd 3:0:8-3:0:8 ; StreamEnd 3:0:8-3:0:8"###,
	),
	(
		"E09",
		"{]",
		r###"StreamStart 0:0:0-0:0:0 ; FlowMappingStart 0:0:0-0:1:1 ; FlowSequenceEnd 0:1:1-0:2:2 ; StreamEnd 1:0:2-1:0:2"###,
	),
	(
		"E10",
		"- []: []",
		r###"StreamStart 0:0:0-0:0:0 ; BlockSequenceStart 0:0:0-0:0:0 ; BlockEntry 0:0:0-0:1:1 ; BlockMappingStart 0:2:2-0:2:2 ; Key 0:2:2-0:2:2 ; FlowSequenceStart 0:2:2-0:3:3 ; FlowSequenceEnd 0:3:3-0:4:4 ; Value 0:4:4-0:5:5 ; FlowSequenceStart 0:6:6-0:7:7 ; FlowSequenceEnd 0:7:7-0:8:8 ; BlockEnd 1:0:8-1:0:8 ; BlockEnd 1:0:8-1:0:8 ; StreamEnd 1:0:8-1:0:8"###,
	),
	(
		"E11",
		"? \n[]: ",
		r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:1:1 ; Key 1:0:3-1:0:3 ; FlowSequenceStart 1:0:3-1:1:4 ; FlowSequenceEnd 1:1:4-1:2:5 ; Value 1:2:5-1:3:6 ; BlockEnd 2:0:7-2:0:7 ; StreamEnd 2:0:7-2:0:7"###,
	),
];

/// Assert that `out` reads `count` opening brackets and then the end of the
/// stream, with no error.
fn assert_nests_without_error(out: &str, count: usize) {
	assert!(!out.contains("ERR"), "{out}");
	let parts: Vec<&str> = out.split(" ; ").collect();
	let end = format!("StreamEnd 1:0:{count}-1:0:{count}");
	assert_eq!(parts.last().copied(), Some(end.as_str()), "{out}");
	let opened = parts
		.iter()
		.filter(|part| part.starts_with("FlowSequenceStart"))
		.count();
	assert_eq!(opened, count, "{out}");
}

#[test]
fn flow_rows_are_read_as_the_table_says() {
	for (label, input, expected) in TABLE {
		assert_eq!(dump(input, Limits::default()), *expected, "row {label}");
	}
}

#[test]
fn errors_are_those_of_the_old_library() {
	for (label, input, _) in TABLE {
		if label.starts_with('E') && *label <= "E07" {
			assert_old_library_agrees(input);
		}
	}
}

#[test]
fn flow_nesting_up_to_the_compose_limit_is_read() {
	for count in [99, 100] {
		assert_nests_without_error(&dump(&"[".repeat(count), Limits::compose()), count);
	}
	let closed_then_opened = format!("{}{}", "[".repeat(100), "][");
	let out = dump(&closed_then_opened, Limits::compose());
	assert!(!out.contains("ERR"), "{out}");
}

#[test]
fn flow_nesting_over_the_compose_limit_is_refused() {
	let refused =
		"StreamStart 0:0:0-0:0:0 ; ERR flow nesting limit exceeded at line 1 column 101 @100";
	assert_eq!(dump(&"[".repeat(101), Limits::compose()), refused);
	assert_eq!(dump(&"{".repeat(101), Limits::compose()), refused);
	let mixed = format!("{}[", "[{".repeat(50));
	assert_eq!(dump(&mixed, Limits::compose()), refused);
}

#[test]
fn flow_nesting_is_not_limited_by_default() {
	assert_nests_without_error(&dump(&"[".repeat(101), Limits::default()), 101);
}

#[test]
fn sibling_collections_do_not_nest() {
	let out = dump(&"[]".repeat(101), Limits::compose());
	assert!(!out.contains("ERR"), "{out}");
	assert!(out.ends_with(" ; StreamEnd 1:0:202-1:0:202"), "{out}");
}

#[test]
fn a_megabyte_of_brackets_is_scanned_on_a_small_stack() {
	let handle = std::thread::Builder::new()
		.stack_size(256 * 1024)
		.spawn(|| {
			let input = "[".repeat(1 << 20);
			let mut scanner = Scanner::new(&input, Limits::default());
			let mut count = 0_usize;
			loop {
				match scanner.next_token() {
					Ok(Some(_)) => count += 1,
					Ok(None) => break,
					Err(error) => panic!("no error expected, got {error}"),
				}
			}
			count
		})
		.expect("the thread starts");
	assert_eq!(
		handle.join().expect("the scan does not panic"),
		(1 << 20) + 2
	);
}
