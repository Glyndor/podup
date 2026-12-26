use std::fmt::Debug;

use serde::de::{IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer};

use crate::de::{node_from_str, value_from_str};
use crate::error::Error;
use crate::limits::Limits;
use crate::value::Value;

/// The text of a reading: the value's text, or the error's place and text.
fn render<T: Debug>(result: Result<T, Error>) -> String {
	match result {
		Ok(value) => format!("ok {value:?}"),
		Err(error) => format!(
			"err {:?} {error}",
			error
				.location()
				.map(|at| (at.index(), at.line(), at.column()))
		),
	}
}

/// The same text for the library in use.
fn old_render<T: Debug>(result: Result<T, yaml_serde::Error>) -> String {
	match result {
		Ok(value) => format!("ok {value:?}"),
		Err(error) => format!(
			"err {:?} {error}",
			error
				.location()
				.map(|at| (at.index(), at.line(), at.column()))
		),
	}
}

/// Each input reads the same way with the nodes and with the library in use.
fn same<S: AsRef<str>>(inputs: &[S]) {
	for input in inputs {
		let input = input.as_ref();
		let ours = render(node_from_str::<Value>(input, Limits::default()));
		let theirs = old_render(yaml_serde::from_str::<yaml_serde::Value>(input));
		assert_eq!(ours, theirs, "input {input:?}");
	}
}

const VALUES: &[&str] = &[
	"",
	"--- ",
	"~",
	"true",
	"false",
	"-1",
	"1.5",
	".inf",
	"x",
	"\"q\"",
	"'s'",
	"a: 1\nb: [1, 2]\n",
	"- - 1\n  - 2\n- {a: b}\n",
	"a: &x [1]\nb: *x\n",
	"18446744073709551615\n",
	"-9223372036854775808\n",
	"1e3\n",
	"0x1f\n",
	"0o17\n",
	"[]\n",
	"{}\n",
	"a:\n  b:\n    c: d\n",
];

const TAGS: &[&str] = &[
	"!x 5",
	"! 5",
	"!x \"5\"",
	"!x [1]",
	"!x {a: !y 2}",
	"!!int 5",
	"!!python/x [1]",
	"a: &k !t 1\nb: *k",
];

/// The inputs the library refuses, and the one deep enough to hit the limit.
fn errors() -> Vec<String> {
	let mut inputs: Vec<String> = [
		"a: 1\na: 2\n",
		"a:\n  - {b: 1, b: 2}\n",
		"a: !!int x\n",
		"a: !t [!!bool y]\n",
		"a: 18446744073709551616\n",
		"a: &x [*x]\n",
		"a: *nope\n",
		"a: 1\nb: [\n",
		"a: 1\n---\nb: 2\n",
	]
	.iter()
	.map(|text| text.to_string())
	.collect();
	inputs.push("[".repeat(200) + &"]".repeat(200));
	inputs
}

/// Every input of the tests above, for the comparison with the tree builder.
fn all_inputs() -> Vec<String> {
	let mut inputs: Vec<String> = VALUES
		.iter()
		.chain(TAGS.iter())
		.map(|text| text.to_string())
		.collect();
	inputs.extend(errors());
	inputs
}

/// Nine levels of ten aliases: each level names the previous one ten times,
/// so the last one expands to a billion values.
fn laughs() -> String {
	let mut text = String::from(
		"a0: &l0 [\"lol\", \"lol\", \"lol\", \"lol\", \"lol\", \"lol\", \"lol\", \"lol\", \"lol\", \"lol\"]\n",
	);
	for level in 1..9 {
		let refs = vec![format!("*l{}", level - 1); 10].join(", ");
		text.push_str(&format!("a{level}: &l{level} [{refs}]\n"));
	}
	text
}

#[test]
fn values_match_the_old_library() {
	same(VALUES);
}

#[test]
fn tags_match_the_old_library() {
	same(TAGS);
}

#[test]
fn errors_match_the_old_library() {
	same(&errors());
}

#[test]
fn repetition_is_refused_as_before() {
	same(&[laughs()]);
}

#[test]
fn nodes_build_the_same_value_as_the_tree_builder() {
	for input in all_inputs() {
		assert_eq!(
			render(node_from_str::<Value>(&input, Limits::default())),
			render(value_from_str(&input, Limits::default())),
			"input {input:?}"
		);
	}
}

#[test]
fn skipping_recurses_into_nothing() {
	let deep = "[".repeat(1000) + &"]".repeat(1000);
	for input in [deep.as_str(), "a: &x [*x]\n"] {
		let ours = node_from_str::<IgnoredAny>(input, Limits::default());
		assert!(ours.is_ok(), "input {input:?}");
		let theirs = yaml_serde::from_str::<IgnoredAny>(input);
		assert!(theirs.is_ok(), "input {input:?}");
	}
}

/// A visitor that reads the first item of a sequence or the first entry of a
/// mapping, and leaves the rest unread.
#[derive(Debug)]
struct FirstOnly;

impl<'de> Deserialize<'de> for FirstOnly {
	fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
		deserializer.deserialize_any(FirstOnlyVisitor)
	}
}

struct FirstOnlyVisitor;

impl<'de> Visitor<'de> for FirstOnlyVisitor {
	type Value = FirstOnly;

	fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		formatter.write_str("a sequence or a mapping")
	}

	fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<FirstOnly, A::Error> {
		seq.next_element::<IgnoredAny>()?;
		Ok(FirstOnly)
	}

	fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<FirstOnly, A::Error> {
		map.next_entry::<IgnoredAny, IgnoredAny>()?;
		Ok(FirstOnly)
	}
}

#[test]
fn leftover_entries_are_an_error() {
	for input in ["[1, 2, 3]", "{a: 1, b: 2}"] {
		let ours = render(node_from_str::<FirstOnly>(input, Limits::default()));
		assert!(ours.starts_with("err "), "input {input:?}: {ours}");
		let theirs = old_render(yaml_serde::from_str::<FirstOnly>(input));
		assert_eq!(ours, theirs, "input {input:?}");
	}
}
