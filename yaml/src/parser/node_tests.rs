//! The nodes read at the top of a document: their properties and content, the
//! aliases, the empty nodes, and the refusals of a node that has no content.

use crate::limits::Limits;
use crate::parser::{dump, Parser};

#[rustfmt::skip]
const NODES: &[(&str, &str, &[&str])] = &[
	("N01", "a", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "=VAL Plain \"a\" p 0:0:0-0:1:1", "-DOC 1:0:1-1:0:1", "-STR 1:0:1-1:0:1"]),
	("N02", "a b\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "=VAL Plain \"a b\" p 0:0:0-0:3:3", "-DOC 1:0:4-1:0:4", "-STR 1:0:4-1:0:4"]),
	("N03", "'a''b'\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "=VAL SingleQuoted \"a'b\" q 0:0:0-0:6:6", "-DOC 1:0:7-1:0:7", "-STR 1:0:7-1:0:7"]),
	("N04", "\"a\\tb\"\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "=VAL DoubleQuoted \"a\\tb\" q 0:0:0-0:6:6", "-DOC 1:0:7-1:0:7", "-STR 1:0:7-1:0:7"]),
	("N05", "|\n x\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "=VAL Literal \"x\\n\" q 0:0:0-2:0:5", "-DOC 2:0:5-2:0:5", "-STR 2:0:5-2:0:5"]),
	("N06", ">\n x\n y\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "=VAL Folded \"x y\\n\" q 0:0:0-3:0:8", "-DOC 3:0:8-3:0:8", "-STR 3:0:8-3:0:8"]),
	("N07", "--- a\n", &["+STR 0:0:0-0:0:0", "+DOC --- 0:0:0-0:3:3", "=VAL Plain \"a\" p 0:4:4-0:5:5", "-DOC 1:0:6-1:0:6", "-STR 1:0:6-1:0:6"]),
	("N08", "&a x\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "=VAL &a Plain \"x\" p 0:0:0-0:4:4", "-DOC 1:0:5-1:0:5", "-STR 1:0:5-1:0:5"]),
	("N09", "!t x\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "=VAL <!t> Plain \"x\" 0:0:0-0:4:4", "-DOC 1:0:5-1:0:5", "-STR 1:0:5-1:0:5"]),
	("N10", "! x\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "=VAL <!> Plain \"x\" p 0:0:0-0:3:3", "-DOC 1:0:4-1:0:4", "-STR 1:0:4-1:0:4"]),
	("N11", "!!str x\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "=VAL <tag:yaml.org,2002:str> Plain \"x\" 0:0:0-0:7:7", "-DOC 1:0:8-1:0:8", "-STR 1:0:8-1:0:8"]),
	("N12", "!<x:y> x\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "=VAL <x:y> Plain \"x\" 0:0:0-0:8:8", "-DOC 1:0:9-1:0:9", "-STR 1:0:9-1:0:9"]),
	("N13", "!<%00> x\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "=VAL <> Plain \"x\" 0:0:0-0:8:8", "-DOC 1:0:9-1:0:9", "-STR 1:0:9-1:0:9"]),
	("N14", "&a !t x\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "=VAL &a <!t> Plain \"x\" 0:0:0-0:7:7", "-DOC 1:0:8-1:0:8", "-STR 1:0:8-1:0:8"]),
	("N15", "!t &a x\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "=VAL &a <!t> Plain \"x\" 0:0:0-0:7:7", "-DOC 1:0:8-1:0:8", "-STR 1:0:8-1:0:8"]),
	("N16", "--- &a\n", &["+STR 0:0:0-0:0:0", "+DOC --- 0:0:0-0:3:3", "=VAL &a Plain \"\" p 0:4:4-0:6:6", "-DOC 1:0:7-1:0:7", "-STR 1:0:7-1:0:7"]),
	("N17", "--- !t\n", &["+STR 0:0:0-0:0:0", "+DOC --- 0:0:0-0:3:3", "=VAL <!t> Plain \"\" 0:4:4-0:6:6", "-DOC 1:0:7-1:0:7", "-STR 1:0:7-1:0:7"]),
	("N18", "--- &a !t\n", &["+STR 0:0:0-0:0:0", "+DOC --- 0:0:0-0:3:3", "=VAL &a <!t> Plain \"\" 0:4:4-0:9:9", "-DOC 1:0:10-1:0:10", "-STR 1:0:10-1:0:10"]),
	("N19", "--- !\n", &["+STR 0:0:0-0:0:0", "+DOC --- 0:0:0-0:3:3", "=VAL <!> Plain \"\" 0:4:4-0:5:5", "-DOC 1:0:6-1:0:6", "-STR 1:0:6-1:0:6"]),
	("N20", "%TAG !e! tag:e,\n--- !e!x v\n", &["+STR 0:0:0-0:0:0", "+DOC --- %TAG !e! tag:e, 0:0:0-1:3:19", "=VAL <tag:e,x> Plain \"v\" 1:4:20-1:10:26", "-DOC 2:0:27-2:0:27", "-STR 2:0:27-2:0:27"]),
	("N21", "%TAG !! z:\n--- !!str b\n", &["+STR 0:0:0-0:0:0", "+DOC --- %TAG !! z: 0:0:0-1:3:14", "=VAL <z:str> Plain \"b\" 1:4:15-1:11:22", "-DOC 2:0:23-2:0:23", "-STR 2:0:23-2:0:23"]),
	("N22", "%TAG ! y:\n--- !a b\n", &["+STR 0:0:0-0:0:0", "+DOC --- %TAG ! y: 0:0:0-1:3:13", "=VAL <y:a> Plain \"b\" 1:4:14-1:8:18", "-DOC 2:0:19-2:0:19", "-STR 2:0:19-2:0:19"]),
	("N23", "*a\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "=ALI *a 0:0:0-0:2:2", "-DOC 1:0:3-1:0:3", "-STR 1:0:3-1:0:3"]),
	("N24", "--- *a\n", &["+STR 0:0:0-0:0:0", "+DOC --- 0:0:0-0:3:3", "=ALI *a 0:4:4-0:6:6", "-DOC 1:0:7-1:0:7", "-STR 1:0:7-1:0:7"]),
	("N25", "!t *a", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "=VAL <!t> Plain \"\" 0:0:0-0:2:2", "-DOC 0:3:3-0:3:3", "ERR did not find expected <document start> at line 1 column 4 @3"]),
	("N26", "&x *a", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "=VAL &x Plain \"\" p 0:0:0-0:2:2", "-DOC 0:3:3-0:3:3", "ERR did not find expected <document start> at line 1 column 4 @3"]),
	("N27", "! *a", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "=VAL <!> Plain \"\" 0:0:0-0:1:1", "-DOC 0:2:2-0:2:2", "ERR did not find expected <document start> at line 1 column 3 @2"]),
	("N28", "&a &b x", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "=VAL &a Plain \"\" p 0:0:0-0:2:2", "-DOC 0:3:3-0:3:3", "ERR did not find expected <document start> at line 1 column 4 @3"]),
	("N29", "!a !b x", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "=VAL <!a> Plain \"\" 0:0:0-0:2:2", "-DOC 0:3:3-0:3:3", "ERR did not find expected <document start> at line 1 column 4 @3"]),
	("N30", "...\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "ERR did not find expected node content, while parsing a block node @0"]),
	("N31", "}", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "ERR did not find expected node content, while parsing a block node @0"]),
	("N32", "]", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "ERR did not find expected node content, while parsing a block node @0"]),
	("N33", ",", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "ERR did not find expected node content, while parsing a block node @0"]),
	("N34", "\n&a !h!x v\n", &["+STR 0:0:0-0:0:0", "+DOC 1:0:1-1:0:1", "ERR found undefined tag handle at line 2 column 4, while parsing a node at line 2 column 1 @4"]),
	("N35", "--- !h!x v\n", &["+STR 0:0:0-0:0:0", "+DOC --- 0:0:0-0:3:3", "ERR found undefined tag handle at line 1 column 5, while parsing a node @4"]),
	("N36", "%TAG !e! x:\n---\n!e!a b\n--- !e!a b\n", &["+STR 0:0:0-0:0:0", "+DOC --- %TAG !e! x: 0:0:0-1:3:15", "=VAL <x:a> Plain \"b\" 2:0:16-2:6:22", "-DOC 3:0:23-3:0:23", "+DOC --- 3:0:23-3:3:26", "ERR found undefined tag handle at line 4 column 5, while parsing a node @27"]),
];

/// The first events of a stream: enough to show how a collection starts,
/// without the states that read its content.
#[rustfmt::skip]
const STARTS: &[(&str, &str, &[&str])] = &[
	("T01", "[", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ [] 0:0:0-0:1:1"]),
	("T02", "{", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP {} 0:0:0-0:1:1"]),
	("T03", "- a", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ 0:0:0-0:0:0"]),
	("T04", "a: 1", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP 0:0:0-0:0:0"]),
	("T05", "? a\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP 0:0:0-0:0:0"]),
	("T06", "&a !t [x]", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ [] &a <!t> explicit 0:0:0-0:7:7"]),
	("T07", "&a {", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP {} &a 0:0:0-0:4:4"]),
	("T08", "!t\n- a\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ <!t> explicit 0:0:0-1:0:3"]),
	("T09", "&a\n&b c: d\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP &a 0:0:0-1:0:3"]),
	("T10", "!<%00> [a]", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ [] <> 0:0:0-0:8:8"]),
	("T11", "! [x]", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ [] <!> explicit 0:0:0-0:3:3"]),
];

/// The first `count` events of `input`, as `dump` gives them.
fn first(input: &str, count: usize) -> Vec<String> {
	let mut events = dump(input, Limits::default());
	events.truncate(count);
	events
}

#[test]
fn nodes() {
	for (name, input, expected) in NODES {
		assert_eq!(dump(input, Limits::default()), *expected, "{name}");
	}
}

#[test]
fn starts() {
	for (name, input, expected) in STARTS {
		assert_eq!(first(input, 3), *expected, "{name}");
	}
}

#[test]
fn a_flow_node_with_nothing_names_the_flow_node() {
	let mut parser = Parser::new("[,", Limits::default());
	parser
		.scanner
		.next_token()
		.expect("the scanner reads the stream start");
	parser
		.scanner
		.next_token()
		.expect("the scanner reads the flow sequence start");
	let error = parser
		.node(false, false)
		.expect_err("a flow node needs content");
	assert_eq!(
		error.to_string(),
		"did not find expected node content at line 1 column 2, while parsing a flow node"
	);
	assert_eq!(error.location().map(|at| at.index()), Some(1));
}

/// Tags whose text would begin with a NUL byte. The scanner cuts a suffix and a
/// `%TAG` prefix at their first NUL, as libyaml's C strings are, so the tag is
/// the text before it: an empty tag is no tag for the implicit rule.
#[rustfmt::skip]
const NUL_TAGS: &[(&str, &str, &[&str])] = &[
	("U01", "!<%00x> a", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "=VAL <> Plain \"a\" 0:0:0-0:9:9", "-DOC 1:0:9-1:0:9", "-STR 1:0:9-1:0:9"]),
	("U02", "!%00x a", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "=VAL <!> Plain \"a\" p 0:0:0-0:7:7", "-DOC 1:0:7-1:0:7", "-STR 1:0:7-1:0:7"]),
	("U03", "!<%00> a", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "=VAL <> Plain \"a\" 0:0:0-0:8:8", "-DOC 1:0:8-1:0:8", "-STR 1:0:8-1:0:8"]),
	("U04", "%TAG ! %00\n---\n!x a\n", &["+STR 0:0:0-0:0:0", "+DOC --- %TAG !  0:0:0-1:3:14", "=VAL <x> Plain \"a\" 2:0:15-2:4:19", "-DOC 3:0:20-3:0:20", "-STR 3:0:20-3:0:20"]),
	("U05", "%TAG !h! %00x\n---\n!h!y a\n", &["+STR 0:0:0-0:0:0", "+DOC --- %TAG !h!  0:0:0-1:3:17", "=VAL <y> Plain \"a\" 2:0:18-2:6:24", "-DOC 3:0:25-3:0:25", "-STR 3:0:25-3:0:25"]),
	("U06", "%TAG ! %00x\n---\n!y a\n", &["+STR 0:0:0-0:0:0", "+DOC --- %TAG !  0:0:0-1:3:15", "=VAL <y> Plain \"a\" 2:0:16-2:4:20", "-DOC 3:0:21-3:0:21", "-STR 3:0:21-3:0:21"]),
	("U07", "!<%00x> [a]", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ [] <> 0:0:0-0:9:9", "=VAL Plain \"a\" p 0:9:9-0:10:10", "-SEQ 0:10:10-0:11:11", "-DOC 1:0:11-1:0:11", "-STR 1:0:11-1:0:11"]),
];

/// What the library in use loads from each input of `NUL_TAGS`, as its
/// `Debug` text. A tag that does not begin with `!` is not kept in a loaded
/// value, so only the `!` tags of the table can be compared with it.
#[rustfmt::skip]
const NUL_TAGS_OLD: &[(&str, &str)] = &[
	("U01", "String(\"a\")"),
	("U02", "TaggedValue { tag: !!, value: String(\"a\") }"),
	("U03", "String(\"a\")"),
	("U04", "String(\"a\")"),
	("U05", "String(\"a\")"),
	("U06", "String(\"a\")"),
	("U07", "Sequence [String(\"a\")]"),
];

#[test]
fn nul_tags() {
	for (name, input, expected) in NUL_TAGS {
		assert_eq!(dump(input, Limits::default()), *expected, "{name}");
	}
}

#[test]
fn nul_tags_old_library() {
	for ((name, input, _), (old_name, expected)) in NUL_TAGS.iter().zip(NUL_TAGS_OLD) {
		assert_eq!(name, old_name);
		let loaded = yaml_serde::from_str::<yaml_serde::Value>(input)
			.expect("the library in use loads the input");
		assert_eq!(format!("{loaded:?}"), *expected, "{name}");
	}
}

/// Rows of the reviewers' list (nodes). The expected values are the reference's;
/// the comments say where the reviewer's reading differed.
#[rustfmt::skip]
const CASES: &[(&str, &str, &[&str])] = &[
	// A tagged double-quoted scalar: the tag is present, so neither implicit flag.
	("C07", "!t \"a\"", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "=VAL <!t> DoubleQuoted \"a\" 0:0:0-0:6:6", "-DOC 1:0:6-1:0:6", "-STR 1:0:6-1:0:6"]),
	// The lone `!` on a quoted scalar: plain-implicit set, quoted-implicit clear.
	("C08", "! \"a\"", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "=VAL <!> DoubleQuoted \"a\" p 0:0:0-0:5:5", "-DOC 1:0:5-1:0:5", "-STR 1:0:5-1:0:5"]),
	// An undefined handle with no content after it: the tag is refused, not the
	// missing content (the tag is read before the content is looked at).
	("C09", "--- !h!x", &["+STR 0:0:0-0:0:0", "+DOC --- 0:0:0-0:3:3", "ERR found undefined tag handle at line 1 column 5, while parsing a node @4"]),
];

#[test]
fn cases() {
	for (name, input, expected) in CASES {
		assert_eq!(dump(input, Limits::default()), *expected, "{name}");
	}
}

/// The library's refusal of C09, read from the library.
#[test]
fn c09_is_refused_where_the_library_refuses() {
	let error = yaml_serde::from_str::<yaml_serde::Value>("--- !h!x")
		.expect_err("the library refuses the input");
	let at = error.location().expect("a place");
	assert_eq!(
		(error.to_string(), at.index()),
		(
			"found undefined tag handle at line 1 column 5, while parsing a node".to_owned(),
			4
		)
	);
}

/// A block sequence start is no flow node: the node reads in flow context, and
/// the reference gives the flow message for a block start (the block start token
/// is not accepted there).
#[test]
fn c10_a_block_sequence_is_no_node_in_flow_context() {
	let mut parser = Parser::new("- a", Limits::default());
	parser
		.scanner
		.next_token()
		.expect("the scanner reads the stream start");
	let error = parser
		.node(false, false)
		.expect_err("a flow node needs content");
	assert_eq!(
		error.to_string(),
		"did not find expected node content, while parsing a flow node"
	);
	assert_eq!(error.location().map(|at| at.index()), Some(0));
}

/// Rows of the reviewers' rounds 5 (deduplicated): each expected value is what
/// our parser gives and what the library in use gives, where it shows one.
#[rustfmt::skip]
const ROUND5: &[(&str, &str, &[&str])] = &[
	("R5-08", "!%FF x\n", &["+STR 0:0:0-0:0:0", "ERR found an incorrect leading UTF-8 octet at line 1 column 2, while parsing a tag @1"]),
	("R5-10", "&a \"x\"", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "=VAL &a DoubleQuoted \"x\" q 0:0:0-0:6:6", "-DOC 1:0:6-1:0:6", "-STR 1:0:6-1:0:6"]),
	("R5-18", "!<%C0%AF> x\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "=VAL <\u{FFFD}\u{FFFD}> Plain \"x\" 0:0:0-0:11:11", "-DOC 1:0:12-1:0:12", "-STR 1:0:12-1:0:12"]),
	("R5-19", "!<%FF> a", &["+STR 0:0:0-0:0:0", "ERR found an incorrect leading UTF-8 octet at line 1 column 3, while parsing a tag @2"]),
	("R5-21", "--- !t &a\n", &["+STR 0:0:0-0:0:0", "+DOC --- 0:0:0-0:3:3", "=VAL &a <!t> Plain \"\" 0:4:4-0:9:9", "-DOC 1:0:10-1:0:10", "-STR 1:0:10-1:0:10"]),
	("R5-22", "&a !t *b", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "=VAL &a <!t> Plain \"\" 0:0:0-0:5:5", "-DOC 0:6:6-0:6:6", "ERR did not find expected <document start> at line 1 column 7 @6"]),
	("R5-23", "%TAG !e! x:\n---\n!e![a]\n", &["+STR 0:0:0-0:0:0", "+DOC --- %TAG !e! x: 0:0:0-1:3:15", "ERR did not find expected tag URI at line 3 column 4, while parsing a tag at line 3 column 1 @19"]),
	("R5-24", "%TAG !e! x:\n---\n!e!%C3%28 a\n", &["+STR 0:0:0-0:0:0", "+DOC --- %TAG !e! x: 0:0:0-1:3:15", "ERR found an incorrect trailing UTF-8 octet at line 3 column 7, while parsing a tag at line 3 column 1 @22"]),
	("R5-25", "--- !<%00x>\n", &["+STR 0:0:0-0:0:0", "+DOC --- 0:0:0-0:3:3", "=VAL <> Plain \"\" p 0:4:4-0:11:11", "-DOC 1:0:12-1:0:12", "-STR 1:0:12-1:0:12"]),
	("R5-26", "%TAG ! y:\n---\n! x\n", &["+STR 0:0:0-0:0:0", "+DOC --- %TAG ! y: 0:0:0-1:3:13", "=VAL <!> Plain \"x\" p 2:0:14-2:3:17", "-DOC 3:0:18-3:0:18", "-STR 3:0:18-3:0:18"]),
	("R5-27", "!<!> x\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "=VAL <!> Plain \"x\" p 0:0:0-0:6:6", "-DOC 1:0:7-1:0:7", "-STR 1:0:7-1:0:7"]),
	("R5-30", "!t |\n x\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "=VAL <!t> Literal \"x\\n\" 0:0:0-2:0:8", "-DOC 2:0:8-2:0:8", "-STR 2:0:8-2:0:8"]),
	("R5-31", "--- !<%00>\n", &["+STR 0:0:0-0:0:0", "+DOC --- 0:0:0-0:3:3", "=VAL <> Plain \"\" p 0:4:4-0:10:10", "-DOC 1:0:11-1:0:11", "-STR 1:0:11-1:0:11"]),
	("R5-32", "%TAG !e! %00\n---\n!e!%21 a\n", &["+STR 0:0:0-0:0:0", "+DOC --- %TAG !e!  0:0:0-1:3:16", "=VAL <!> Plain \"a\" p 2:0:17-2:8:25", "-DOC 3:0:26-3:0:26", "-STR 3:0:26-3:0:26"]),
	("R5-33", "!<%00> \"a\"\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "=VAL <> DoubleQuoted \"a\" 0:0:0-0:10:10", "-DOC 1:0:11-1:0:11", "-STR 1:0:11-1:0:11"]),
];

#[test]
fn round5() {
	for (name, input, expected) in ROUND5 {
		assert_eq!(dump(input, Limits::default()), *expected, "{name}");
	}
}

/// A block mapping start read as a flow node is refused as the block sequence
/// start was (C10): the flow message, at the start of the content.
#[test]
fn c11_a_block_mapping_is_no_node_in_flow_context() {
	let mut parser = Parser::new("a: 1", Limits::default());
	parser
		.scanner
		.next_token()
		.expect("the scanner reads the stream start");
	let error = parser
		.node(false, false)
		.expect_err("a flow node needs content");
	assert_eq!(
		error.to_string(),
		"did not find expected node content, while parsing a flow node"
	);
	assert_eq!(error.location().map(|at| at.index()), Some(0));
}
