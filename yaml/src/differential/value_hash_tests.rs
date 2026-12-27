//! Values that differ must hash apart. Hash values are not compared with the old
//! type; only the inequality of two of our hashes is asserted. The case of
//! `-1` against `u64::MAX` is not here: both types write the same eight bytes
//! for those two numbers, so they collide in both.

use super::value_mirror::{both, hash_of};
use crate::number::Number;
use crate::value::{Mapping, Tag, TaggedValue, Value};

fn tagged(text: &str) -> Value {
	Value::Tagged(Box::new(TaggedValue {
		tag: Tag::new("x"),
		value: Value::String(text.to_string()),
	}))
}

#[test]
fn different_values_hash_apart() {
	let pairs = [
		(
			Value::Number(Number::from(1u64)),
			Value::Number(Number::from(2u64)),
		),
		(both("{a: 1}").1, both("{a: 2}").1),
		(both("[null]").1, both("[false]").1),
		(Value::Bool(true), Value::Bool(false)),
		(tagged("a"), tagged("b")),
		(
			Value::String("a".to_string()),
			Value::String("b".to_string()),
		),
	];
	for (index, (first, second)) in pairs.iter().enumerate() {
		assert_ne!(
			hash_of(first),
			hash_of(second),
			"pair {index}: {first:?} and {second:?}"
		);
	}
}

#[test]
fn the_kinds_of_empty_values_hash_apart() {
	let kinds = [
		Value::Null,
		Value::Bool(false),
		Value::Number(Number::from(0u64)),
		Value::Sequence(vec![]),
		Value::Mapping(Mapping::new()),
	];
	for (index, first) in kinds.iter().enumerate() {
		for second in kinds.iter().skip(index + 1) {
			assert_ne!(hash_of(first), hash_of(second), "{first:?} and {second:?}");
		}
	}
}
