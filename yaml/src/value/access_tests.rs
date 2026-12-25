use super::*;
use crate::differential::value_mirror::{both, Old};
use crate::value::{Tag, TaggedValue};

const TEXTS: &[&str] = &[
	"null",
	"!x null",
	"true",
	"!x false",
	"0",
	"-1",
	"18446744073709551615",
	"-9223372036854775808",
	"9223372036854775808",
	"1.5",
	"-0.0",
	".nan",
	".inf",
	"!x 7",
	"\"\"",
	"a",
	"!x a",
	"\"true\"",
	"[]",
	"!x [1]",
	"{}",
	"!x {a: 1}",
];

/// The texts as pairs of both types, and a value with two tags, one inside the
/// other.
fn all() -> Vec<(Old, Value)> {
	let mut pairs: Vec<(Old, Value)> = TEXTS.iter().map(|text| both(text)).collect();
	pairs.push((
		Old::Tagged(Box::new(yaml_serde::value::TaggedValue {
			tag: yaml_serde::value::Tag::new("x"),
			value: Old::Tagged(Box::new(yaml_serde::value::TaggedValue {
				tag: yaml_serde::value::Tag::new("y"),
				value: Old::from("a"),
			})),
		})),
		Value::Tagged(Box::new(TaggedValue {
			tag: Tag::new("x"),
			value: Value::Tagged(Box::new(TaggedValue {
				tag: Tag::new("y"),
				value: Value::String("a".to_string()),
			})),
		})),
	));
	pairs
}

#[test]
fn every_accessor_on_every_value() {
	for (old, new) in all() {
		assert_eq!(
			format!("{:?}", old.as_bool()),
			format!("{:?}", new.as_bool())
		);
		assert_eq!(format!("{:?}", old.as_i64()), format!("{:?}", new.as_i64()));
		assert_eq!(format!("{:?}", old.as_u64()), format!("{:?}", new.as_u64()));
		assert_eq!(
			format!("{:?}", old.as_f64().map(f64::to_bits)),
			format!("{:?}", new.as_f64().map(f64::to_bits))
		);
		assert_eq!(format!("{:?}", old.as_str()), format!("{:?}", new.as_str()));
		assert_eq!(
			format!("{:?}", old.as_sequence()),
			format!("{:?}", new.as_sequence())
		);
		assert_eq!(
			format!("{:?}", old.as_mapping()),
			format!("{:?}", new.as_mapping())
		);
		assert_eq!(old.is_null(), new.is_null());
	}
}

#[test]
fn as_mapping_mut_writes_through_tags() {
	for (mut old, mut new) in all() {
		if let Some(mapping) = old.as_mapping_mut() {
			mapping.insert(Old::from("k"), Old::Null);
		}
		if let Some(mapping) = new.as_mapping_mut() {
			mapping.insert(Value::String("k".to_string()), Value::Null);
		}
		assert_eq!(format!("{old:?}"), format!("{new:?}"));
	}
}

#[test]
fn the_signature_is_usable_as_a_function() {
	for (old, new) in all() {
		assert_eq!(
			format!("{:?}", Some(&old).and_then(Old::as_mapping)),
			format!("{:?}", Some(&new).and_then(Value::as_mapping))
		);
		assert_eq!(
			format!("{:?}", Some(&old).and_then(Old::as_str)),
			format!("{:?}", Some(&new).and_then(Value::as_str))
		);
	}
}

#[test]
fn a_long_tag_chain_is_walked_by_a_loop() {
	let mut old = Old::from("a");
	let mut new = Value::String("a".to_string());
	for _ in 0..129 {
		old = Old::Tagged(Box::new(yaml_serde::value::TaggedValue {
			tag: yaml_serde::value::Tag::new("t"),
			value: old,
		}));
		new = Value::Tagged(Box::new(TaggedValue {
			tag: Tag::new("t"),
			value: new,
		}));
	}
	assert_eq!(old.as_str(), Some("a"));
	assert_eq!(new.as_str(), Some("a"));
}

/// `!x !y` around `old` and `new`, in both types.
fn tagged_twice(old: Old, new: Value) -> (Old, Value) {
	(
		Old::Tagged(Box::new(yaml_serde::value::TaggedValue {
			tag: yaml_serde::value::Tag::new("x"),
			value: Old::Tagged(Box::new(yaml_serde::value::TaggedValue {
				tag: yaml_serde::value::Tag::new("y"),
				value: old,
			})),
		})),
		Value::Tagged(Box::new(TaggedValue {
			tag: Tag::new("x"),
			value: Value::Tagged(Box::new(TaggedValue {
				tag: Tag::new("y"),
				value: new,
			})),
		})),
	)
}

#[test]
fn accessors_look_through_two_tags() {
	let mut old_map = yaml_serde::Mapping::new();
	old_map.insert(Old::from("a"), Old::from(1u64));
	let mut new_map = Mapping::new();
	new_map.insert(Value::String("a".to_string()), Value::from(1u64));
	let (mut old, mut new) = tagged_twice(Old::Mapping(old_map), Value::Mapping(new_map));
	assert_eq!(
		old.as_mapping_mut().is_some(),
		new.as_mapping_mut().is_some()
	);
	if let Some(mapping) = old.as_mapping_mut() {
		mapping.insert(Old::from("k"), Old::Null);
	}
	if let Some(mapping) = new.as_mapping_mut() {
		mapping.insert(Value::String("k".to_string()), Value::Null);
	}
	assert_eq!(
		format!("{old:?}"),
		format!("{new:?}"),
		"mapping under two tags"
	);

	let (old, new) = tagged_twice(Old::from(7u64), Value::from(7u64));
	assert_eq!(
		format!("{:?}", old.as_i64()),
		format!("{:?}", new.as_i64()),
		"as_i64"
	);
	assert_eq!(
		format!("{:?}", old.as_u64()),
		format!("{:?}", new.as_u64()),
		"as_u64"
	);
	assert_eq!(
		format!("{:?}", old.as_f64().map(f64::to_bits)),
		format!("{:?}", new.as_f64().map(f64::to_bits)),
		"as_f64"
	);
	assert_eq!(
		format!("{:?}", old.as_bool()),
		format!("{:?}", new.as_bool()),
		"as_bool"
	);
	assert_eq!(old.is_null(), new.is_null(), "is_null of a number");

	let (old, new) = tagged_twice(Old::Null, Value::Null);
	assert_eq!(old.is_null(), new.is_null(), "is_null of null");
}
