//! Edge cases the value tests did not hold: mappings as keys in another order,
//! NaN and negative zero as keys, panics of tagged values, and numbers of
//! different kinds. Each row compares with the old type on the same expression.

use super::value_mirror::{both, from_old, panic_text, Old};
use crate::number::Number;
use crate::value::{Mapping, Value};

#[test]
fn equal_mapping_keys_in_another_order_compare_alike() {
	let (old_a, new_a) = both("{{a: 1, b: 2}: x, {a: 9}: y}");
	let (old_b, new_b) = both("{{b: 2, a: 1}: x, {a: 9}: y}");
	assert_eq!(
		format!("{:?}", old_a.partial_cmp(&old_b)),
		format!("{:?}", new_a.partial_cmp(&new_b)),
		"a against b"
	);
	assert_eq!(
		format!("{:?}", old_b.partial_cmp(&old_a)),
		format!("{:?}", new_b.partial_cmp(&new_a)),
		"b against a"
	);
	assert_eq!(old_a == old_b, new_a == new_b, "==");
}

#[test]
fn nan_keys_in_another_order_compare_alike() {
	let (old_a, new_a) = both("{.nan: 1, 0: 2}");
	let (old_b, new_b) = both("{0: 2, .nan: 1}");
	assert_eq!(
		format!("{:?}", old_a.partial_cmp(&old_b)),
		format!("{:?}", new_a.partial_cmp(&new_b)),
		"a against b"
	);
	assert_eq!(
		format!("{:?}", old_b.partial_cmp(&old_a)),
		format!("{:?}", new_b.partial_cmp(&new_a)),
		"b against a"
	);
	assert_eq!(
		format!("{:?}", old_a.partial_cmp(&old_a.clone())),
		format!("{:?}", new_a.partial_cmp(&new_a.clone())),
		"a against its clone"
	);
	assert_eq!(
		format!("{:?}", old_b.partial_cmp(&old_b.clone())),
		format!("{:?}", new_b.partial_cmp(&new_b.clone())),
		"b against its clone"
	);
}

#[test]
fn negative_zero_key_is_found_by_zero_values() {
	let (Old::Mapping(old), Value::Mapping(new)) = both("{-0.0: a}") else {
		panic!("the text is a mapping");
	};
	let old_zero = Old::from(0u64);
	let new_zero = Value::from(0);
	let old_float = Old::from(0.0f64);
	let new_float = Value::from(0.0f64);
	let old_negative = Old::from(-0.0f64);
	let new_negative = Value::from(-0.0f64);
	assert_eq!(
		format!("{:?}", old.get(&old_zero)),
		format!("{:?}", new.get(&new_zero)),
		"get 0"
	);
	assert_eq!(
		format!("{:?}", old.get(&old_negative)),
		format!("{:?}", new.get(&new_negative)),
		"get -0.0"
	);
	assert_eq!(
		format!("{:?}", old.get(&old_float)),
		format!("{:?}", new.get(&new_float)),
		"get 0.0"
	);
	assert_eq!(
		old.contains_key(&old_zero),
		new.contains_key(&new_zero),
		"contains 0"
	);
	assert_eq!(
		old.contains_key(&old_negative),
		new.contains_key(&new_negative),
		"contains -0.0"
	);
	assert_eq!(
		old.contains_key(&old_float),
		new.contains_key(&new_float),
		"contains 0.0"
	);
}

#[test]
fn entry_of_nan_twice_or_insert_once() {
	let (mut old, mut new) = (yaml_serde::Mapping::new(), Mapping::new());
	let old_first = old
		.entry(Old::from(f64::NAN))
		.or_insert(Old::from(1u64))
		.clone();
	let new_first = new
		.entry(Value::Number(Number::from(f64::NAN)))
		.or_insert(Value::Number(Number::from(1u64)))
		.clone();
	let old_second = old
		.entry(Old::from(f64::NAN))
		.or_insert(Old::from(1u64))
		.clone();
	let new_second = new
		.entry(Value::Number(Number::from(f64::NAN)))
		.or_insert(Value::Number(Number::from(1u64)))
		.clone();
	assert_eq!(
		format!("{old_first:?}"),
		format!("{new_first:?}"),
		"first value"
	);
	assert_eq!(
		format!("{old_second:?}"),
		format!("{new_second:?}"),
		"second value"
	);
	assert_eq!(old.len(), new.len(), "len");
	assert_eq!(format!("{old:?}"), format!("{new:?}"), "mapping");
}

#[test]
fn tagged_sequence_index_panics_or_writes_as_the_old() {
	let (mut old, mut new) = both("!x [1, 2]");
	let old_panic = panic_text(|| {
		old[2] = Old::from(0u64);
	});
	let new_panic = panic_text(|| {
		new[2] = Value::Number(Number::from(0u64));
	});
	assert!(old_panic.is_some(), "the old write did not panic");
	assert_eq!(old_panic, new_panic, "index 2");
	old[1] = Old::from(0u64);
	new[1] = Value::Number(Number::from(0u64));
	assert_eq!(format!("{old:?}"), format!("{new:?}"), "index 1");
}

#[test]
fn tagged_null_index_panics_or_writes_as_the_old() {
	let (mut old, mut new) = both("!x null");
	let old_panic = panic_text(|| {
		old[0] = Old::from(1u64);
	});
	let new_panic = panic_text(|| {
		new[0] = Value::Number(Number::from(1u64));
	});
	assert!(old_panic.is_some(), "the old write did not panic");
	assert_eq!(old_panic, new_panic, "index 0");
	let old_key_panic = panic_text(|| {
		old["a"] = Old::from(1u64);
	});
	let new_key_panic = panic_text(|| {
		new["a"] = Value::Number(Number::from(1u64));
	});
	assert!(old_key_panic.is_some(), "the old key write did not panic");
	assert_eq!(old_key_panic, new_key_panic, "key a");
}

#[test]
fn nested_nan_key_inserted_twice() {
	let (old_inner, new_inner) = both("{.nan: 1}");
	let (old_apart, new_apart) = both("{.nan: 1}");
	let mut old = yaml_serde::Mapping::new();
	let mut new = Mapping::new();
	old.insert(old_inner.clone(), Old::from("x"));
	new.insert(new_inner, Value::from("x"));
	old.insert(old_apart.clone(), Old::from("y"));
	new.insert(new_apart.clone(), Value::from("y"));
	assert_eq!(old.len(), new.len(), "len");
	assert_eq!(format!("{old:?}"), format!("{new:?}"), "mapping");
	assert_eq!(
		old_inner == old_apart,
		from_old(&old_inner) == from_old(&old_apart),
		"=="
	);
	assert_eq!(
		format!("{:?}", old.get(&old_apart)),
		format!("{:?}", new.get(&new_apart)),
		"lookup"
	);
	assert_eq!(
		format!("{:?}", old.get(&old_inner)),
		format!("{:?}", new.get(from_old(&old_inner))),
		"lookup of the clone"
	);
}

#[test]
fn numbers_of_different_kinds_compare_as_the_old() {
	assert_eq!(
		Old::from(u64::MAX) == -1i64,
		Value::from(u64::MAX) == -1i64,
		"u64::MAX == -1i64"
	);
	assert_eq!(
		Old::from(-1i64) == u64::MAX,
		Value::from(-1i64) == u64::MAX,
		"-1i64 == u64::MAX"
	);
	assert_eq!(
		Old::from(i64::MIN) == i64::MIN as f64,
		Value::from(i64::MIN) == i64::MIN as f64,
		"i64::MIN == i64::MIN as f64"
	);
	assert_eq!(
		Old::from(256u64) == 0u8,
		Value::from(256u64) == 0u8,
		"256u64 == 0u8"
	);
	assert_eq!(
		Old::from(-1i64) == 255u8,
		Value::from(-1i64) == 255u8,
		"-1i64 == 255u8"
	);
}
