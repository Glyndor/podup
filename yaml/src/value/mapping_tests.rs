use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use super::*;
use crate::differential::value_mirror::{both, hash_of, Old};
use crate::number::Number;

fn mapping(text: &str) -> Mapping {
	match both(text).1 {
		Value::Mapping(mapping) => mapping,
		_ => panic!("{text} is not a mapping"),
	}
}

/// The hash the type computed before: the same entry hashes with fixed keys.
fn fixed_key_hash(mapping: &Mapping) -> u64 {
	let mut xor = 0;
	for (key, value) in mapping {
		let mut entry = DefaultHasher::new();
		key.hash(&mut entry);
		value.hash(&mut entry);
		xor ^= entry.finish();
	}
	hash_of(&xor)
}

#[test]
fn equal_mappings_in_another_order_hash_equally() {
	let (first, second) = (mapping("{a: 1, b: 2}"), mapping("{b: 2, a: 1}"));
	assert!(first == second);
	assert_eq!(hash_of(&first), hash_of(&second));
}

#[test]
fn mapping_key_is_found_by_an_equal_one_built_apart() {
	let (old_key, new_key) = both("{a: 1, b: 2}");
	let (old_other, new_other) = both("{b: 2, a: 1}");
	let mut old = yaml_serde::Mapping::new();
	old.insert(old_key, Old::from("x"));
	let mut new = Mapping::new();
	new.insert(new_key, Value::from("x"));
	assert_eq!(
		format!("{:?}", old.get(&old_other)),
		format!("{:?}", new.get(&new_other)),
		"lookup by an equal key built apart"
	);
	assert_eq!(old.len(), new.len(), "len");
}

#[test]
fn entry_hashes_are_not_the_fixed_key_ones() {
	let samples = [
		"{a: 1}",
		"{a: 1, b: 2}",
		"{1: x, 2: y}",
		"{a: 1, b: 2, c: 3}",
	];
	assert!(
		samples
			.iter()
			.any(|text| hash_of(&mapping(text)) != fixed_key_hash(&mapping(text))),
		"every sample hashes with fixed keys"
	);
}

#[test]
fn nested_mappings_in_another_order_are_equal_and_hash_alike() {
	let (old_a, new_a) = both("{a: {b: 1, c: 2}}");
	let (old_b, new_b) = both("{a: {c: 2, b: 1}}");
	assert_eq!(old_a == old_b, new_a == new_b, "==");
	assert!(new_a == new_b, "nested mappings in another order are equal");
	assert_eq!(hash_of(&new_a), hash_of(&new_b), "hash");
}

#[test]
fn nested_mapping_key_is_found_in_another_order() {
	let (old_key, new_key) = both("{a: {x: 1, y: 2}}");
	let (old_other, new_other) = both("{a: {y: 2, x: 1}}");
	let mut old = yaml_serde::Mapping::new();
	old.insert(old_key, Old::from("v"));
	let mut new = Mapping::new();
	new.insert(new_key, Value::from("v"));
	assert_eq!(
		format!("{:?}", old.get(&old_other)),
		format!("{:?}", new.get(&new_other)),
		"lookup with the nested entries in another order"
	);
}

#[test]
fn inserting_an_equal_mapping_key_replaces_the_value() {
	let (old_first, new_first) = both("{a: 1, b: 2}");
	let (old_second, new_second) = both("{b: 2, a: 1}");
	let mut old = yaml_serde::Mapping::new();
	let mut new = Mapping::new();
	old.insert(old_first, Old::from("first"));
	new.insert(new_first, Value::from("first"));
	let old_returned = old.insert(old_second, Old::from("second"));
	let new_returned = new.insert(new_second, Value::from("second"));
	assert_eq!(
		format!("{old_returned:?}"),
		format!("{new_returned:?}"),
		"returned"
	);
	assert_eq!(old.len(), new.len(), "len");
	assert_eq!(
		format!("{:?}", old.iter().collect::<Vec<_>>()),
		format!("{:?}", new.iter().collect::<Vec<_>>()),
		"entries"
	);
}

#[test]
fn collect_with_equal_mapping_keys_keeps_first_place_last_value() {
	let (old_a, new_a) = both("{a: 1, b: 2}");
	let (old_b, new_b) = both("{b: 2, a: 1}");
	let old: yaml_serde::Mapping = vec![
		(old_a, Old::from("first")),
		(Old::from("other"), Old::from("middle")),
		(old_b, Old::from("last")),
	]
	.into_iter()
	.collect();
	let new: Mapping = vec![
		(new_a, Value::from("first")),
		(Value::from("other"), Value::from("middle")),
		(new_b, Value::from("last")),
	]
	.into_iter()
	.collect();
	assert_eq!(old.len(), new.len(), "len");
	assert_eq!(
		format!("{:?}", old.iter().collect::<Vec<_>>()),
		format!("{:?}", new.iter().collect::<Vec<_>>()),
		"entries"
	);
}

#[test]
fn keys_and_nested_order_take_part_in_the_hash() {
	for (first, second) in [("{a: 1}", "{b: 1}"), ("{a: [1, 2]}", "{a: [2, 1]}")] {
		assert_ne!(
			hash_of(&both(first).1),
			hash_of(&both(second).1),
			"{first} and {second}"
		);
	}
}

#[test]
fn sequence_of_equal_mappings_compares_and_hashes_alike() {
	let (old_a, new_a) = both("[{b: 2, a: 1}]");
	let (old_b, new_b) = both("[{a: 1, b: 2}]");
	assert_eq!(old_a == old_b, new_a == new_b, "==");
	assert!(new_a == new_b, "ours: equal");
	assert_eq!(hash_of(&new_a), hash_of(&new_b), "hash");
}

#[test]
fn inserting_over_a_null_returns_the_null() {
	let mut old = yaml_serde::Mapping::new();
	let mut new = Mapping::new();
	old.insert(Old::from("a"), Old::Null);
	new.insert(Value::from("a"), Value::Null);
	let old_returned = old.insert(Old::from("a"), Old::from(1u64));
	let new_returned = new.insert(Value::from("a"), Value::from(1u64));
	assert_eq!(
		format!("{old_returned:?}"),
		format!("{new_returned:?}"),
		"returned"
	);
	assert_eq!(old.len(), new.len(), "len");
	assert_eq!(format!("{old:?}"), format!("{new:?}"), "mapping");
}

fn negative_zero_key() -> (Old, Value) {
	(Old::from(-0.0f64), Value::Number(Number::from(-0.0f64)))
}

#[test]
fn zero_as_a_value_compares_and_hashes_as_the_old() {
	let (old_a, new_a) = both("{a: 0.0}");
	let (old_b, new_b) = both("{a: -0.0}");
	assert_eq!(old_a == old_b, new_a == new_b, "==");
	if new_a == new_b {
		assert_eq!(hash_of(&new_a), hash_of(&new_b), "hash");
	}
}

#[test]
fn insert_of_negative_zero_then_zero_keeps_the_first_key() {
	let mut old = yaml_serde::Mapping::new();
	let mut new = Mapping::new();
	let (old_key, new_key) = negative_zero_key();
	old.insert(old_key, Old::from("a"));
	new.insert(new_key, Value::from("a"));
	let old_returned = old.insert(Old::from(0.0f64), Old::from("b"));
	let new_returned = new.insert(Value::Number(Number::from(0.0f64)), Value::from("b"));
	assert_eq!(
		format!("{old_returned:?}"),
		format!("{new_returned:?}"),
		"returned"
	);
	assert_eq!(format!("{old:?}"), format!("{new:?}"), "mapping");
	let (old_expected, new_expected) = both("{0.0: b}");
	assert!(
		Old::Mapping(old.clone()) == old_expected,
		"old equal to {{0.0: b}}"
	);
	assert!(
		Value::Mapping(new.clone()) == new_expected,
		"ours equal to {{0.0: b}}"
	);
	assert_eq!(
		hash_of(&Value::Mapping(new)),
		hash_of(&new_expected),
		"hash"
	);
}

#[test]
fn stored_negative_zero_key_is_found_by_zero() {
	let (old_key, new_key) = both("{a: -0.0}");
	let (old_other, new_other) = both("{a: 0.0}");
	let mut old = yaml_serde::Mapping::new();
	old.insert(old_key, Old::from("v"));
	let mut new = Mapping::new();
	new.insert(new_key, Value::from("v"));
	assert_eq!(
		format!("{:?}", old.get(&old_other)),
		format!("{:?}", new.get(&new_other)),
		"get with zero"
	);
}

#[test]
fn first_use_from_eight_threads_hashes_alike() {
	let main = hash_of(&both("{a: 1, b: 2}").1);
	let handles: Vec<_> = (0..8)
		.map(|_| std::thread::spawn(|| hash_of(&both("{a: 1, b: 2}").1)))
		.collect();
	for handle in handles {
		assert_eq!(handle.join().expect("thread"), main, "hash in a thread");
	}
}

#[test]
fn collect_of_pairs_matches_the_parsed_mapping() {
	let old: yaml_serde::Mapping = vec![
		(Old::from("a"), Old::from(1u64)),
		(Old::from("b"), Old::from(2u64)),
		(Old::from("a"), Old::from(3u64)),
	]
	.into_iter()
	.collect();
	let new: Mapping = vec![
		(Value::from("a"), Value::from(1u64)),
		(Value::from("b"), Value::from(2u64)),
		(Value::from("a"), Value::from(3u64)),
	]
	.into_iter()
	.collect();
	let (old_expected, new_expected) = both("{a: 3, b: 2}");
	assert!(Old::Mapping(old.clone()) == old_expected, "old");
	assert!(Value::Mapping(new.clone()) == new_expected, "ours");
	assert_eq!(
		hash_of(&Value::Mapping(new)),
		hash_of(&new_expected),
		"hash"
	);

	let old: yaml_serde::Mapping = vec![
		(Old::from(-0.0f64), Old::from("a")),
		(Old::from(0.0f64), Old::from("b")),
	]
	.into_iter()
	.collect();
	let new: Mapping = vec![
		(Value::Number(Number::from(-0.0f64)), Value::from("a")),
		(Value::Number(Number::from(0.0f64)), Value::from("b")),
	]
	.into_iter()
	.collect();
	let (old_expected, new_expected) = both("{0.0: b}");
	assert!(Old::Mapping(old) == old_expected, "old with zeros");
	assert!(
		Value::Mapping(new.clone()) == new_expected,
		"ours with zeros"
	);
	assert_eq!(
		hash_of(&Value::Mapping(new)),
		hash_of(&new_expected),
		"hash with zeros"
	);
}

#[test]
fn nan_keys_compare_and_hash_as_the_old() {
	let (old_a, new_a) = both("{.nan: 1}");
	let (old_b, new_b) = both("{.nan: 1}");
	assert_eq!(old_a == old_b, new_a == new_b, "{{.nan: 1}} parsed twice");
	if new_a == new_b {
		assert_eq!(hash_of(&new_a), hash_of(&new_b), "hash");
	}
	let (old_c, new_c) = both("{a: .nan}");
	let (old_d, new_d) = both("{a: .nan}");
	assert_eq!(old_c == old_d, new_c == new_d, "{{a: .nan}} built apart");
	if new_c == new_d {
		assert_eq!(hash_of(&new_c), hash_of(&new_d), "hash");
	}
}

#[test]
fn thousand_entries_forward_and_reverse_compare_alike() {
	let mut old_forward = yaml_serde::Mapping::new();
	let mut new_forward = Mapping::new();
	let mut old_reverse = yaml_serde::Mapping::new();
	let mut new_reverse = Mapping::new();
	for index in 0..1000_u64 {
		old_forward.insert(Old::from(format!("k{index}")), Old::from(index));
		new_forward.insert(Value::from(format!("k{index}")), Value::from(index));
	}
	for index in (0..1000_u64).rev() {
		old_reverse.insert(Old::from(format!("k{index}")), Old::from(index));
		new_reverse.insert(Value::from(format!("k{index}")), Value::from(index));
	}
	assert_eq!(old_forward == old_reverse, new_forward == new_reverse, "==");
	if new_forward == new_reverse {
		assert_eq!(hash_of(&new_forward), hash_of(&new_reverse), "hash");
	}
}

#[test]
fn tagged_key_and_plain_key_compare_as_the_old() {
	let (old_a, new_a) = both("{!x k: 1}");
	let (old_b, new_b) = both("{x k: 1}");
	assert_eq!(old_a == old_b, new_a == new_b, "==");
	if new_a == new_b {
		assert_eq!(hash_of(&new_a), hash_of(&new_b), "hash");
	}
}
