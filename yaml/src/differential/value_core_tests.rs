use super::value_mirror::{both, from_old, hash_of, old, panic_text, Old};
use crate::number::Number;
use crate::value::{Mapping, Tag, TaggedValue, Value};

const TEXTS: &[&str] = &[
	"null",
	"~",
	"true",
	"false",
	"0",
	"1",
	"-1",
	"18446744073709551615",
	"-9223372036854775808",
	"1.0",
	"0.0",
	"-0.0",
	".nan",
	".inf",
	"-.inf",
	"1e16",
	"\"\"",
	"\"1\"",
	"a",
	"[]",
	"[1, a, null]",
	"{}",
	"{a: 1, b: [x]}",
	"{b: [x], a: 1}",
	"!x a",
	"!y a",
	"!x [1]",
	"!x {a: 1}",
	"!reset null",
	"!!str 1",
	"{1: a, 1.0: b, '1': c, true: d, null: e, .nan: f}",
	"{[1]: a, {a: 1}: b, !x k: c}",
	"[[[{a: {b: !t [c]}}]]]",
];

/// Every text as the old type reads it and as ours is built from it.
fn pairs() -> Vec<(Old, Value)> {
	TEXTS.iter().map(|text| both(text)).collect()
}

/// A mapping parsed from `text`, in both types.
fn mapping_pair(text: &str) -> (yaml_serde::Mapping, Mapping) {
	match both(text) {
		(Old::Mapping(old), Value::Mapping(new)) => (old, new),
		_ => panic!("{text} is not a mapping"),
	}
}

/// Inserts `value` under `key` in both types and compares what came back and
/// the mapping after it.
fn insert_pair(
	old: &mut yaml_serde::Mapping,
	new: &mut Mapping,
	key: (Old, Value),
	value: (Old, Value),
) {
	let old_returned = old.insert(key.0, value.0);
	let new_returned = new.insert(key.1, value.1);
	assert_eq!(format!("{old_returned:?}"), format!("{new_returned:?}"));
	assert_eq!(format!("{old:?}"), format!("{new:?}"));
	assert_eq!(old.len(), new.len());
}

/// A string key or value, in both types.
fn string(text: &str) -> (Old, Value) {
	(Old::from(text), Value::String(text.to_string()))
}

/// An unsigned number, in both types.
fn number(value: u64) -> (Old, Value) {
	(Old::from(value), Value::Number(Number::from(value)))
}

/// A tag with a string inside, in both types.
fn tagged(tag: &str, text: &str) -> (Old, Value) {
	(
		Old::Tagged(Box::new(yaml_serde::value::TaggedValue {
			tag: yaml_serde::value::Tag::new(tag),
			value: Old::from(text),
		})),
		Value::Tagged(Box::new(TaggedValue {
			tag: Tag::new(tag),
			value: Value::String(text.to_string()),
		})),
	)
}

/// A value nested `depth` times, the wrapper chosen by `level % 4`: a sequence
/// of one, a mapping with key `k`, a tag `t`, and a mapping with the value as
/// its key. Both types are built with their constructors, without parsing.
fn nest(depth: usize) -> (Old, Value) {
	let mut out = (Old::Null, Value::Null);
	for level in 0..depth {
		let (old_inner, new_inner) = out;
		out = match level % 4 {
			0 => (
				Old::Sequence(vec![old_inner]),
				Value::Sequence(vec![new_inner]),
			),
			1 => {
				let mut old = yaml_serde::Mapping::new();
				old.insert(Old::from("k"), old_inner);
				let mut new = Mapping::new();
				new.insert(Value::String("k".to_string()), new_inner);
				(Old::Mapping(old), Value::Mapping(new))
			}
			2 => (
				Old::Tagged(Box::new(yaml_serde::value::TaggedValue {
					tag: yaml_serde::value::Tag::new("t"),
					value: old_inner,
				})),
				Value::Tagged(Box::new(TaggedValue {
					tag: Tag::new("t"),
					value: new_inner,
				})),
			),
			_ => {
				let mut old = yaml_serde::Mapping::new();
				old.insert(old_inner, Old::from("v"));
				let mut new = Mapping::new();
				new.insert(new_inner, Value::String("v".to_string()));
				(Old::Mapping(old), Value::Mapping(new))
			}
		};
	}
	out
}

#[test]
fn debug_is_the_old_text() {
	for (old, new) in pairs() {
		assert_eq!(format!("{old:?}"), format!("{new:?}"));
		assert_eq!(format!("{old:#?}"), format!("{new:#?}"));
	}
}

#[test]
fn equality_of_every_pair() {
	let pairs = pairs();
	for (old_a, new_a) in &pairs {
		for (old_b, new_b) in &pairs {
			assert_eq!(old_a == old_b, new_a == new_b, "{old_a:?} and {old_b:?}");
		}
	}
}

#[test]
fn equal_values_hash_equally() {
	let pairs = pairs();
	for (old_a, new_a) in &pairs {
		for (old_b, new_b) in &pairs {
			if new_a == new_b {
				assert!(old_a == old_b, "{old_a:?} and {old_b:?}");
				assert_eq!(hash_of(new_a), hash_of(new_b), "{new_a:?} and {new_b:?}");
				assert_eq!(hash_of(old_a), hash_of(old_b), "{old_a:?} and {old_b:?}");
			}
		}
	}
	let (old_one, new_one) = both("{a: 1, b: 2}");
	let (old_two, new_two) = both("{b: 2, a: 1}");
	assert!(old_one == old_two && new_one == new_two);
	assert_eq!(hash_of(&new_one), hash_of(&new_two));
	assert_eq!(hash_of(&old_one), hash_of(&old_two));
	let (old_zero, new_zero) = both("0.0");
	let (old_negative, new_negative) = both("-0.0");
	assert!(old_zero == old_negative && new_zero == new_negative);
	assert_eq!(hash_of(&new_zero), hash_of(&new_negative));
	assert_eq!(hash_of(&old_zero), hash_of(&old_negative));
	let (old_nan, new_nan) = both(".nan");
	assert!(old_nan == old_nan.clone() && new_nan == new_nan.clone());
	assert_eq!(hash_of(&new_nan), hash_of(&new_nan.clone()));
	assert_eq!(hash_of(&old_nan), hash_of(&old_nan.clone()));
	let (old_tagged, new_tagged) = both("!x a");
	let built = tagged("x", "a");
	assert!(old_tagged == built.0 && new_tagged == built.1);
	assert_eq!(hash_of(&new_tagged), hash_of(&built.1));
	assert_eq!(hash_of(&old_tagged), hash_of(&built.0));
}

#[test]
fn clone_is_equal() {
	for (old, new) in pairs() {
		let old_copy = old.clone();
		let new_copy = new.clone();
		assert_eq!(format!("{old_copy:?}"), format!("{new_copy:?}"));
		assert!(old_copy == old);
		assert!(new_copy == new);
	}
}

#[test]
fn default_is_null() {
	assert_eq!(
		format!("{:?}", Old::default()),
		format!("{:?}", Value::default())
	);
	let old_maps = [
		yaml_serde::Mapping::new(),
		yaml_serde::Mapping::default(),
		yaml_serde::Mapping::with_capacity(0),
		yaml_serde::Mapping::with_capacity(8),
	];
	let new_maps = [
		Mapping::new(),
		Mapping::default(),
		Mapping::with_capacity(0),
		Mapping::with_capacity(8),
	];
	for (old, new) in old_maps.iter().zip(new_maps.iter()) {
		assert_eq!(format!("{old:?}"), format!("{new:?}"));
		assert_eq!(old.len(), new.len());
		assert_eq!(old.is_empty(), new.is_empty());
	}
}

#[test]
fn insert_returns_and_keeps_the_place() {
	let (mut old, mut new) = mapping_pair("{a: 1, b: 2, c: 3}");
	insert_pair(&mut old, &mut new, string("a"), number(9));
	insert_pair(&mut old, &mut new, string("d"), number(4));
	insert_pair(&mut old, &mut new, string("b"), (Old::Null, Value::Null));
}

#[test]
fn insert_keeps_the_first_key() {
	let (mut old, mut new) = (yaml_serde::Mapping::new(), Mapping::new());
	let negative_zero = (Old::from(-0.0f64), Value::Number(Number::from(-0.0f64)));
	let positive_zero = (Old::from(0.0f64), Value::Number(Number::from(0.0f64)));
	insert_pair(&mut old, &mut new, negative_zero, number(1));
	insert_pair(&mut old, &mut new, positive_zero, number(2));

	let (mut old, mut new) = (yaml_serde::Mapping::new(), Mapping::new());
	let nan = (Old::from(f64::NAN), Value::Number(Number::from(f64::NAN)));
	insert_pair(&mut old, &mut new, nan.clone(), number(1));
	insert_pair(&mut old, &mut new, nan, number(2));

	let (mut old, mut new) = (yaml_serde::Mapping::new(), Mapping::new());
	insert_pair(&mut old, &mut new, tagged("!x", "k"), number(1));
	insert_pair(&mut old, &mut new, tagged("x", "k"), number(2));
}

#[test]
fn from_iter_keeps_first_place_last_value() {
	let items = vec![
		(string("a"), number(1)),
		(string("b"), number(2)),
		(string("a"), number(3)),
	];
	let old: yaml_serde::Mapping = items
		.iter()
		.map(|(key, value)| (key.0.clone(), value.0.clone()))
		.collect();
	let new: Mapping = items
		.into_iter()
		.map(|(key, value)| (key.1, value.1))
		.collect();
	assert_eq!(format!("{old:?}"), format!("{new:?}"));
}

#[test]
fn mem_take_leaves_empty() {
	let (mut old, mut new) = mapping_pair("{a: 1, b: 2}");
	let old_taken = std::mem::take(&mut old);
	let new_taken = std::mem::take(&mut new);
	assert_eq!(format!("{old_taken:?}"), format!("{new_taken:?}"));
	assert_eq!(format!("{old:?}"), format!("{new:?}"));
}

#[test]
fn deep_values_behave_as_the_old() {
	for depth in [127, 128, 129] {
		std::thread::Builder::new()
			.stack_size(2 * 1024 * 1024)
			.spawn(move || {
				let (old, new) = nest(depth);
				assert_eq!(format!("{old:?}"), format!("{new:?}"), "depth {depth}");
				let old_copy = old.clone();
				let new_copy = new.clone();
				assert!(old_copy == old, "depth {depth}");
				assert!(new_copy == new, "depth {depth}");
				assert_eq!(hash_of(&new_copy), hash_of(&new), "depth {depth}");
			})
			.expect("the thread starts")
			.join()
			.expect("the thread does not panic");
	}
}

#[test]
fn an_empty_tag_panics() {
	let old = panic_text(|| {
		let _ = yaml_serde::value::Tag::new("");
	});
	let new = panic_text(|| {
		let _ = Tag::new("");
	});
	assert!(old.is_some(), "the old tag did not panic");
	assert_eq!(old, new);
}

#[test]
fn from_old_is_the_same_value() {
	for text in TEXTS {
		let old_value = old(text);
		assert_eq!(
			format!("{:?}", from_old(&old_value)),
			format!("{old_value:?}")
		);
	}
}
