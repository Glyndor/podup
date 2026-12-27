use super::*;
use crate::differential::value_mirror::{both, panic_text, Old};
use crate::number::Number;
use crate::value::{Tag, TaggedValue};

const M: &str = "{a: 1, b: 2, c: 3, d: 4, e: 5}";
const K: &str = "{1: n, '1': s, 1.0: f, true: t, null: z, [x]: q, !x k: g, k: h, 0.0: o, .nan: m}";

/// A mapping parsed from `text`, in both types.
fn mapping_pair(text: &str) -> (yaml_serde::Mapping, Mapping) {
	match both(text) {
		(Old::Mapping(old), Value::Mapping(new)) => (old, new),
		_ => panic!("{text} is not a mapping"),
	}
}

/// The lookups of one string, in every form the old type takes.
// The borrows are the forms under test (`&&str`, `&String`), not redundancies.
#[allow(clippy::needless_borrows_for_generic_args)]
fn check_string_lookup(old: &yaml_serde::Mapping, new: &Mapping, key: &str) {
	let owned = key.to_string();
	assert_eq!(
		format!("{:?}", old.get(key)),
		format!("{:?}", new.get(key)),
		"get {key:?}"
	);
	assert_eq!(
		old.contains_key(key),
		new.contains_key(key),
		"contains {key:?}"
	);
	assert_eq!(
		format!("{:?}", old.get(&key)),
		format!("{:?}", new.get(&key)),
		"get &&str {key:?}"
	);
	assert_eq!(
		format!("{:?}", old.get(owned.clone())),
		format!("{:?}", new.get(owned.clone())),
		"get String {key:?}"
	);
	assert_eq!(
		format!("{:?}", old.get(&owned)),
		format!("{:?}", new.get(&owned)),
		"get &String {key:?}"
	);
	assert_eq!(
		old.contains_key(&owned),
		new.contains_key(&owned),
		"contains &String {key:?}"
	);
}

/// The lookups of one value, by value and by reference.
fn check_value_lookup(old: &yaml_serde::Mapping, new: &Mapping, old_key: &Old, new_key: &Value) {
	assert_eq!(
		format!("{:?}", old.get(old_key.clone())),
		format!("{:?}", new.get(new_key.clone())),
		"get {old_key:?}"
	);
	assert_eq!(
		format!("{:?}", old.get(old_key)),
		format!("{:?}", new.get(new_key)),
		"get &value {old_key:?}"
	);
	assert_eq!(
		old.contains_key(old_key),
		new.contains_key(new_key),
		"contains {old_key:?}"
	);
}

/// Removes `key` from both and compares what came back and the mapping.
fn check_remove(old: &mut yaml_serde::Mapping, new: &mut Mapping, key: &str) {
	let old_value = old.remove(key);
	let new_value = new.remove(key);
	assert_eq!(
		format!("{old_value:?}"),
		format!("{new_value:?}"),
		"returned by remove {key:?}"
	);
	assert_eq!(
		format!("{old:?}"),
		format!("{new:?}"),
		"mapping after remove {key:?}"
	);
}

/// A mapping of `size` entries with keys `k0`, `k1`, ... and values `0`, `1`.
fn sized(size: usize) -> (yaml_serde::Mapping, Mapping) {
	let mut old = yaml_serde::Mapping::new();
	let mut new = Mapping::new();
	for index in 0..size {
		let key = format!("k{index}");
		old.insert(Old::String(key.clone()), Old::from(index as u64));
		new.insert(
			Value::String(key),
			Value::Number(Number::from(index as u64)),
		);
	}
	(old, new)
}

#[test]
fn lookup_by_string() {
	for text in [M, K] {
		let (old, new) = mapping_pair(text);
		for key in ["a", "missing", "", "1", "k", "true", "x"] {
			check_string_lookup(&old, &new, key);
		}
	}
}

#[test]
fn lookup_by_value() {
	let (old_k, new_k) = mapping_pair(K);
	for (old_key, new_key) in old_k.keys().zip(new_k.keys()) {
		check_value_lookup(&old_k, &new_k, old_key, new_key);
	}
	let extras = [
		both("-0.0"),
		both(".nan"),
		both("2"),
		(
			Old::Tagged(Box::new(yaml_serde::value::TaggedValue {
				tag: yaml_serde::value::Tag::new("x"),
				value: Old::from("k"),
			})),
			Value::Tagged(Box::new(TaggedValue {
				tag: Tag::new("x"),
				value: Value::String("k".to_string()),
			})),
		),
	];
	for (old_key, new_key) in &extras {
		check_value_lookup(&old_k, &new_k, old_key, new_key);
	}
}

#[test]
fn get_mut_writes_through() {
	let (mut old, mut new) = mapping_pair(M);
	if let Some(value) = old.get_mut("c") {
		*value = Old::Null;
	}
	if let Some(value) = new.get_mut("c") {
		*value = Value::Null;
	}
	assert_eq!(format!("{old:?}"), format!("{new:?}"));
	assert_eq!(old.get_mut("zz").is_none(), new.get_mut("zz").is_none());
	assert_eq!(format!("{old:?}"), format!("{new:?}"));
}

#[test]
fn remove_the_first() {
	let (mut old, mut new) = mapping_pair(M);
	check_remove(&mut old, &mut new, "a");
}

#[test]
fn remove_a_middle() {
	let (mut old, mut new) = mapping_pair(M);
	check_remove(&mut old, &mut new, "c");
}

#[test]
fn remove_the_last() {
	let (mut old, mut new) = mapping_pair(M);
	check_remove(&mut old, &mut new, "e");
}

#[test]
fn remove_twice_and_missing() {
	let (mut old, mut new) = mapping_pair(M);
	check_remove(&mut old, &mut new, "a");
	check_remove(&mut old, &mut new, "a");
	check_remove(&mut old, &mut new, "zz");
}

#[test]
fn remove_all_one_by_one() {
	let (mut old, mut new) = mapping_pair(M);
	for key in ["b", "a", "e", "c", "d"] {
		check_remove(&mut old, &mut new, key);
	}
}

// The borrowed key is the form under test (`&Value`), not a redundancy.
#[test]
#[allow(clippy::needless_borrows_for_generic_args)]
fn remove_the_merge_key() {
	let (mut old, mut new) = mapping_pair("{<<: {x: 1}, a: 2, b: 3}");
	let old_value = old.remove(&Old::String("<<".to_string()));
	let new_value = new.remove(&Value::String("<<".to_string()));
	assert_eq!(format!("{old_value:?}"), format!("{new_value:?}"));
	assert_eq!(format!("{old:?}"), format!("{new:?}"));
	old.insert(Old::from("x"), Old::from(1u64));
	new.insert(
		Value::String("x".to_string()),
		Value::Number(Number::from(1u64)),
	);
	assert_eq!(format!("{old:?}"), format!("{new:?}"));
}

#[test]
fn insert_after_remove_appends() {
	let (mut old, mut new) = mapping_pair(M);
	check_remove(&mut old, &mut new, "b");
	old.insert(Old::from("b"), Old::from(2u64));
	new.insert(
		Value::String("b".to_string()),
		Value::Number(Number::from(2u64)),
	);
	assert_eq!(format!("{old:?}"), format!("{new:?}"));
}

#[test]
fn order_after_remove_for_each_size() {
	for size in [1usize, 2, 3, 50] {
		for position in [0, size / 2, size - 1] {
			let (mut old, mut new) = sized(size);
			let key = format!("k{position}");
			let old_value = old.remove(key.as_str());
			let new_value = new.remove(key.as_str());
			assert_eq!(format!("{old_value:?}"), format!("{new_value:?}"));
			assert_eq!(format!("{old:?}"), format!("{new:?}"), "size {size}");
			old.insert(Old::String(key.clone()), Old::from(99u64));
			new.insert(Value::String(key), Value::Number(Number::from(99u64)));
			assert_eq!(format!("{old:?}"), format!("{new:?}"), "size {size}");
		}
	}
}

#[test]
fn empty() {
	let (mut old, mut new) = (yaml_serde::Mapping::new(), Mapping::new());
	assert_eq!(format!("{:?}", old.get("a")), format!("{:?}", new.get("a")));
	assert_eq!(old.remove("a"), None);
	assert_eq!(new.remove("a"), None);
	assert_eq!(old.contains_key("a"), new.contains_key("a"));
}

#[test]
fn index_finds() {
	let (mut old, mut new) = mapping_pair(M);
	assert_eq!(format!("{:?}", old["a"]), format!("{:?}", new["a"]));
	assert_eq!(
		format!("{:?}", old[String::from("b")]),
		format!("{:?}", new[String::from("b")])
	);
	let old_key = Old::from("d");
	let new_key = Value::String("d".to_string());
	assert_eq!(
		format!("{:?}", old[&old_key]),
		format!("{:?}", new[&new_key])
	);
	old["a"] = Old::from(9u64);
	new["a"] = Value::Number(Number::from(9u64));
	assert_eq!(format!("{old:?}"), format!("{new:?}"));
}

#[test]
fn index_of_a_missing_key_panics() {
	let (mut old, mut new) = mapping_pair(M);
	let old_read = panic_text(|| {
		let _ = &old["zz"];
	});
	let new_read = panic_text(|| {
		let _ = &new["zz"];
	});
	assert!(old_read.is_some(), "the old read did not panic");
	assert_eq!(old_read, new_read);

	let old_write = panic_text(|| {
		old["zz"] = Old::Null;
	});
	let new_write = panic_text(|| {
		new["zz"] = Value::Null;
	});
	assert!(old_write.is_some(), "the old write did not panic");
	assert_eq!(old_write, new_write);
}

#[test]
#[should_panic(expected = "called `Option::unwrap()` on a `None` value")]
fn index_read_of_a_missing_key_panics_as_the_old() {
	let (_, new) = mapping_pair(M);
	let _ = &new["zz"];
}

#[test]
#[should_panic(expected = "called `Option::unwrap()` on a `None` value")]
fn index_write_of_a_missing_key_panics_as_the_old() {
	let (_, mut new) = mapping_pair(M);
	new["zz"] = Value::Null;
}

const MIXED: &str = "{1: n, '1': s, true: t, !x k: g}";

// The borrowed key is the form under test (`&Value`), not a redundancy.
#[test]
#[allow(clippy::needless_borrows_for_generic_args)]
fn string_and_number_keys_stay_apart() {
	let (mut old, mut new) = mapping_pair(MIXED);
	if let Some(value) = old.get_mut("1") {
		*value = Old::from("x");
	}
	if let Some(value) = new.get_mut("1") {
		*value = Value::from("x");
	}
	assert_eq!(format!("{old:?}"), format!("{new:?}"), "get_mut then write");
	assert_eq!(
		old.get_mut("true").is_none(),
		new.get_mut("true").is_none(),
		"get_mut true"
	);
	assert_eq!(
		old.get_mut("k").is_none(),
		new.get_mut("k").is_none(),
		"get_mut k"
	);

	let (mut old, mut new) = mapping_pair(MIXED);
	assert_eq!(
		format!("{:?}", old.remove("1")),
		format!("{:?}", new.remove("1")),
		"remove 1"
	);
	assert_eq!(
		format!("{old:?}"),
		format!("{new:?}"),
		"mapping after remove 1"
	);
	assert_eq!(
		format!("{:?}", old.remove("true")),
		format!("{:?}", new.remove("true"))
	);
	assert_eq!(
		format!("{:?}", old.remove("k")),
		format!("{:?}", new.remove("k"))
	);
	assert_eq!(
		format!("{old:?}"),
		format!("{new:?}"),
		"mapping after the misses"
	);

	let (old, new) = mapping_pair(MIXED);
	assert_eq!(
		format!("{:?}", old["1"]),
		format!("{:?}", new["1"]),
		"index 1"
	);
	let (mut old, mut new) = mapping_pair(MIXED);
	old["1"] = Old::from("x");
	new["1"] = Value::from("x");
	assert_eq!(format!("{old:?}"), format!("{new:?}"), "index write 1");
	let (mut old, mut new) = mapping_pair(MIXED);
	let old_read = panic_text(|| {
		let _ = &old["true"];
	});
	let new_read = panic_text(|| {
		let _ = &new["true"];
	});
	assert!(old_read.is_some(), "the old read did not panic");
	assert_eq!(old_read, new_read, "index read true");
	let old_write = panic_text(|| {
		old["true"] = Old::Null;
	});
	let new_write = panic_text(|| {
		new["true"] = Value::Null;
	});
	assert_eq!(old_write, new_write, "index write true");

	let (mut old, mut new) = mapping_pair("{1: n, '1': s}");
	assert_eq!(
		format!("{:?}", old.remove(&Old::from(1u64))),
		format!("{:?}", new.remove(&Value::Number(Number::from(1u64)))),
		"remove the number 1"
	);
	assert_eq!(format!("{old:?}"), format!("{new:?}"), "string key stays");
}

#[test]
fn empty_and_non_ascii_string_keys() {
	let (mut old, mut new) = mapping_pair("{\"\": 1}");
	assert_eq!(
		format!("{:?}", old.get("")),
		format!("{:?}", new.get("")),
		"get empty"
	);
	assert_eq!(old.contains_key(""), new.contains_key(""), "contains empty");
	assert_eq!(
		format!("{:?}", old.remove("")),
		format!("{:?}", new.remove("")),
		"remove empty"
	);
	assert_eq!(format!("{old:?}"), format!("{new:?}"), "empty after remove");

	let (old, new) = mapping_pair("{\"é\": 1, \"日本\": 2}");
	for key in ["é", "日本", "e"] {
		assert_eq!(
			format!("{:?}", old.get(key)),
			format!("{:?}", new.get(key)),
			"get {key}"
		);
	}
}

// The borrowed keys are the forms under test (`&String`, `&&str`), not
// redundancies.
#[test]
#[allow(clippy::needless_borrows_for_generic_args)]
fn owned_and_borrowed_string_forms_reach_the_entry() {
	let (mut old, mut new) = mapping_pair("{a: 1, c: 3, d: 4}");
	if let Some(value) = old.get_mut(String::from("c")) {
		*value = Old::from(30u64);
	}
	if let Some(value) = new.get_mut(String::from("c")) {
		*value = Value::from(30u64);
	}
	if let Some(value) = old.get_mut(&String::from("d")) {
		*value = Old::from(40u64);
	}
	if let Some(value) = new.get_mut(&String::from("d")) {
		*value = Value::from(40u64);
	}
	assert_eq!(
		format!("{old:?}"),
		format!("{new:?}"),
		"get_mut by owned and borrowed"
	);

	let (mut old, mut new) = mapping_pair("{a: 1, b: 2}");
	assert_eq!(
		format!("{:?}", old.remove(String::from("a"))),
		format!("{:?}", new.remove(String::from("a"))),
		"remove owned"
	);
	assert_eq!(
		format!("{:?}", old.remove(&String::from("b"))),
		format!("{:?}", new.remove(&String::from("b"))),
		"remove borrowed"
	);
	assert_eq!(format!("{old:?}"), format!("{new:?}"), "both keys gone");

	let (old, new) = mapping_pair("{a: 1, b: 2, c: 3}");
	assert_eq!(
		old.contains_key(String::from("a")),
		new.contains_key(String::from("a"))
	);
	assert_eq!(
		old.contains_key(&String::from("b")),
		new.contains_key(&String::from("b"))
	);
	assert_eq!(old.contains_key(&&"c"), new.contains_key(&&"c"));
	assert_eq!(
		old.contains_key(String::from("zz")),
		new.contains_key(String::from("zz"))
	);

	let (mut old, mut new) = mapping_pair("{b: 2, d: 4}");
	old[String::from("b")] = Old::from(9u64);
	new[String::from("b")] = Value::from(9u64);
	old[&&"d"] = Old::from(8u64);
	new[&&"d"] = Value::from(8u64);
	assert_eq!(
		format!("{old:?}"),
		format!("{new:?}"),
		"index writes by owned and double borrow"
	);
}

#[test]
fn missing_keys_on_empty_and_value_keys_panic_alike() {
	let (mut old, mut new) = mapping_pair("{}");
	let old_read = panic_text(|| {
		let _ = &old["a"];
	});
	let new_read = panic_text(|| {
		let _ = &new["a"];
	});
	assert!(old_read.is_some(), "the old read did not panic");
	assert_eq!(old_read, new_read, "read on empty");
	let old_write = panic_text(|| {
		old["a"] = Old::Null;
	});
	let new_write = panic_text(|| {
		new["a"] = Value::Null;
	});
	assert_eq!(old_write, new_write, "write on empty");

	let (mut old, mut new) = mapping_pair("{a: 1}");
	let old_key = Old::String("zz".to_string());
	let new_key = Value::String("zz".to_string());
	let old_read = panic_text(|| {
		let _ = &old[&old_key];
	});
	let new_read = panic_text(|| {
		let _ = &new[&new_key];
	});
	assert!(old_read.is_some(), "the old value-key read did not panic");
	assert_eq!(old_read, new_read, "read by value key");
	let old_write = panic_text(|| {
		old[&old_key] = Old::Null;
	});
	let new_write = panic_text(|| {
		new[&new_key] = Value::Null;
	});
	assert_eq!(old_write, new_write, "write by value key");
}
