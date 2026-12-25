//! The text of `Debug` for values, row by row against the old type: string
//! escapes, every kind of mapping key, and the literal text of each variant.

use super::value_mirror::Old;
use crate::number::Number;
use crate::value::{Mapping, Tag, TaggedValue, Value};

type Pair = (Old, Value);

fn string(text: &str) -> Pair {
	(Old::from(text), Value::String(text.to_string()))
}

fn boolean(flag: bool) -> Pair {
	(Old::from(flag), Value::Bool(flag))
}

fn unsigned(number: u64) -> Pair {
	(Old::from(number), Value::Number(Number::from(number)))
}

fn signed(number: i64) -> Pair {
	(Old::from(number), Value::Number(Number::from(number)))
}

fn float(number: f64) -> Pair {
	(Old::from(number), Value::Number(Number::from(number)))
}

fn null() -> Pair {
	(Old::Null, Value::Null)
}

fn sequence(elements: Vec<Pair>) -> Pair {
	let (old, new): (Vec<Old>, Vec<Value>) = elements.into_iter().unzip();
	(Old::Sequence(old), Value::Sequence(new))
}

fn mapping(entries: Vec<(Pair, Pair)>) -> Pair {
	let mut old = yaml_serde::Mapping::new();
	let mut new = Mapping::new();
	for ((old_key, new_key), (old_value, new_value)) in entries {
		old.insert(old_key, old_value);
		new.insert(new_key, new_value);
	}
	(Old::Mapping(old), Value::Mapping(new))
}

fn tagged(tag: &str, inner: Pair) -> Pair {
	(
		Old::Tagged(Box::new(yaml_serde::value::TaggedValue {
			tag: yaml_serde::value::Tag::new(tag),
			value: inner.0,
		})),
		Value::Tagged(Box::new(TaggedValue {
			tag: Tag::new(tag),
			value: inner.1,
		})),
	)
}

#[test]
fn debug_text_as_the_old() {
	let rows: Vec<(&str, Pair)> = vec![
		("null", null()),
		("bool", boolean(false)),
		("unsigned", unsigned(42)),
		("negative", signed(-7)),
		("quote in a string", string("a\"b")),
		("newline and tab", string("a\nb\tc")),
		("control character", string("\u{7}")),
		("backslash", string("a\\b")),
		("empty string", string("")),
		("non-ascii string", string("é")),
		("sequence", sequence(vec![boolean(true)])),
		("sequence of a quote", sequence(vec![string("a\"b")])),
		("tagged string", tagged("x", string("a"))),
		("tagged quote", tagged("x", string("a\"b"))),
		(
			"mapping with a string key",
			mapping(vec![(string("a"), null())]),
		),
		(
			"mapping with a quote in the key",
			mapping(vec![(string("a\"b"), null())]),
		),
		(
			"mapping with the empty key",
			mapping(vec![(string(""), null())]),
		),
		(
			"mapping with a non-ascii key",
			mapping(vec![(string("é"), null())]),
		),
		(
			"mapping with a number key",
			mapping(vec![(unsigned(1), unsigned(1))]),
		),
		(
			"mapping with a bool key",
			mapping(vec![(boolean(true), null())]),
		),
		(
			"mapping with infinite keys",
			mapping(vec![
				(float(f64::INFINITY), null()),
				(float(f64::NEG_INFINITY), null()),
			]),
		),
		(
			"mapping with the largest integer keys",
			mapping(vec![
				(unsigned(u64::MAX), null()),
				(signed(i64::MIN), null()),
			]),
		),
		(
			"mapping with a mapping key",
			mapping(vec![(mapping(vec![(unsigned(1), null())]), null())]),
		),
		(
			"tagged mapping inside a mapping",
			mapping(vec![(
				string("k"),
				tagged("t", mapping(vec![(unsigned(2), null())])),
			)]),
		),
	];
	for (what, (old, new)) in rows {
		assert_eq!(format!("{old:?}"), format!("{new:?}"), "{what}");
		assert_eq!(format!("{old:#?}"), format!("{new:#?}"), "{what}, pretty");
	}
}
