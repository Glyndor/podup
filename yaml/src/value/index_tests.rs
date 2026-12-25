use super::*;
use crate::differential::value_mirror::{both, panic_text, Old};
use crate::number::Number;

/// Runs `$body` once for each index, with `$old_index` and `$new_index` bound
/// to the same index in the old type and in ours. The kinds cover strings,
/// positions, values and null.
macro_rules! for_each_index {
	($old_index:ident, $new_index:ident, $body:block) => {{
		{
			let $old_index = "a";
			let $new_index = "a";
			$body
		}
		{
			let $old_index = "";
			let $new_index = "";
			$body
		}
		{
			let $old_index = "zz";
			let $new_index = "zz";
			$body
		}
		{
			let $old_index = "1";
			let $new_index = "1";
			$body
		}
		{
			let $old_index = String::from("a");
			let $new_index = String::from("a");
			$body
		}
		{
			let $old_index = 0_usize;
			let $new_index = 0_usize;
			$body
		}
		{
			let $old_index = 1_usize;
			let $new_index = 1_usize;
			$body
		}
		{
			let $old_index = 2_usize;
			let $new_index = 2_usize;
			$body
		}
		{
			let $old_index = usize::MAX;
			let $new_index = usize::MAX;
			$body
		}
		{
			let $old_index = Old::from("a");
			let $new_index = Value::from("a");
			$body
		}
		{
			let $old_index = Old::from(0);
			let $new_index = Value::from(0);
			$body
		}
		{
			let $old_index = Old::from(vec!["k"]);
			let $new_index = Value::from(vec!["k"]);
			$body
		}
		{
			let $old_index = Old::Null;
			let $new_index = Value::Null;
			$body
		}
	}};
}

/// The values of the tests, as pairs of both types.
fn values() -> Vec<(Old, Value)> {
	[
		"null",
		"!x null",
		"true",
		"7",
		"a",
		"[]",
		"[x, y]",
		"!x [x]",
		"{}",
		"{a: 1, 0: z, '1': s, 1.0: f, [k]: q}",
		"!x {a: {b: [c]}}",
	]
	.iter()
	.map(|text| both(text))
	.collect()
}

#[test]
fn get_of_every_value_by_every_index() {
	for (old, new) in values() {
		for_each_index!(old_index, new_index, {
			assert_eq!(
				format!("{:?}", old.get(old_index)),
				format!("{:?}", new.get(new_index))
			);
		});
	}
}

#[test]
fn get_mut_of_every_value_by_every_index() {
	for (old, new) in values() {
		for_each_index!(old_index, new_index, {
			let (mut old_copy, mut new_copy) = (old.clone(), new.clone());
			let old_found = if let Some(slot) = old_copy.get_mut(old_index) {
				*slot = Old::Bool(true);
				true
			} else {
				false
			};
			let new_found = if let Some(slot) = new_copy.get_mut(new_index) {
				*slot = Value::Bool(true);
				true
			} else {
				false
			};
			assert_eq!(old_found, new_found);
			assert_eq!(format!("{old_copy:?}"), format!("{new_copy:?}"));
		});
	}
}

#[test]
fn brackets_read_null_for_what_is_missing() {
	for (old, new) in values() {
		for_each_index!(old_index, new_index, {
			assert_eq!(
				format!("{:?}", old[old_index]),
				format!("{:?}", new[new_index])
			);
		});
		assert_eq!(
			format!("{:?}", old["a"]["b"][0]["c"]),
			format!("{:?}", new["a"]["b"][0]["c"])
		);
	}
}

#[test]
fn brackets_write_or_panic() {
	for (old, new) in values() {
		for_each_index!(old_index, new_index, {
			let (mut old_copy, mut new_copy) = (old.clone(), new.clone());
			let old_panic = panic_text(|| {
				old_copy[old_index] = Old::from(9);
			});
			let new_panic = panic_text(|| {
				new_copy[new_index] = Value::from(9);
			});
			assert_eq!(old_panic, new_panic);
			assert_eq!(format!("{old_copy:?}"), format!("{new_copy:?}"));
		});
	}
}

#[test]
fn brackets_write_inserts_deeply() {
	let mut old = Old::Null;
	old["a"]["b"]["c"] = Old::from(true);
	let mut new = Value::Null;
	new["a"]["b"]["c"] = Value::Bool(true);
	assert_eq!(format!("{old:?}"), format!("{new:?}"));
}

#[test]
fn brackets_on_a_tagged_null_panic() {
	let (mut old, mut new) = both("!x null");
	let old_panic = panic_text(|| {
		old["a"] = Old::Null;
	});
	let new_panic = panic_text(|| {
		new["a"] = Value::Null;
	});
	assert!(old_panic.is_some(), "the old write did not panic");
	assert_eq!(old_panic, new_panic);
}

/// `{u64::MAX: big, -1: neg}`, in both types.
fn big_and_negative() -> (Old, Value) {
	let mut old = yaml_serde::Mapping::new();
	old.insert(Old::from(u64::MAX), Old::from("big"));
	old.insert(Old::from(-1i64), Old::from("neg"));
	let mut new = Mapping::new();
	new.insert(Value::Number(Number::from(u64::MAX)), Value::from("big"));
	new.insert(Value::Number(Number::from(-1i64)), Value::from("neg"));
	(Old::Mapping(old), Value::Mapping(new))
}

#[test]
fn position_does_not_wrap_into_a_negative_key() {
	let (mut old, mut new) = big_and_negative();
	assert_eq!(
		format!("{:?}", old.get(usize::MAX)),
		format!("{:?}", new.get(usize::MAX)),
		"get usize::MAX"
	);
	old[usize::MAX] = Old::from("x");
	new[usize::MAX] = Value::from("x");
	assert_eq!(format!("{old:?}"), format!("{new:?}"), "write usize::MAX");
	assert_eq!(
		old.as_mapping().map(|m| m.len()),
		new.as_mapping().map(|m| m.len()),
		"len"
	);
}

#[test]
fn string_and_number_keys_stay_apart_through_the_index() {
	let (mut old, mut new) = both("{}");
	old["1"] = Old::from("s");
	new["1"] = Value::from("s");
	old[1_usize] = Old::from("n");
	new[1_usize] = Value::from("n");
	assert_eq!(format!("{old:?}"), format!("{new:?}"), "two entries");
	assert_eq!(
		old.as_mapping().map(|m| m.len()),
		new.as_mapping().map(|m| m.len()),
		"len"
	);
	assert_eq!(
		format!("{:?}", old.get("1")),
		format!("{:?}", new.get("1")),
		"get \"1\""
	);
	assert_eq!(
		format!("{:?}", old.get(1_usize)),
		format!("{:?}", new.get(1_usize)),
		"get 1"
	);
	assert_eq!(
		format!("{:?}", old.get(Old::from("1"))),
		format!("{:?}", new.get(Value::from("1"))),
		"get by string value"
	);
	assert_eq!(
		format!("{:?}", old.get(Old::from(1u64))),
		format!("{:?}", new.get(Value::from(1u64))),
		"get by number value"
	);
}

#[test]
fn string_key_written_then_read_by_borrowed_form() {
	let (mut old, mut new) = both("{}");
	old["a"] = Old::from(1u64);
	new["a"] = Value::from(1u64);
	assert_eq!(
		format!("{:?}", old.get("a")),
		format!("{:?}", new.get("a")),
		"get"
	);
	assert_eq!(format!("{old:?}"), format!("{new:?}"), "mapping");
}

#[test]
fn repeated_write_replaces_and_keeps_its_place() {
	let (mut old, mut new) = both("{}");
	old["a"] = Old::from(1u64);
	new["a"] = Value::from(1u64);
	old["a"] = Old::from(2u64);
	new["a"] = Value::from(2u64);
	assert_eq!(
		format!("{old:?}"),
		format!("{new:?}"),
		"string key written twice"
	);
	assert_eq!(
		old.as_mapping().map(|m| m.len()),
		new.as_mapping().map(|m| m.len()),
		"len after a string key"
	);

	let (mut old, mut new) = both("{}");
	old[0_usize] = Old::from(1u64);
	new[0_usize] = Value::from(1u64);
	old[0_usize] = Old::from(2u64);
	new[0_usize] = Value::from(2u64);
	assert_eq!(
		format!("{old:?}"),
		format!("{new:?}"),
		"position written twice"
	);
	assert_eq!(
		old.as_mapping().map(|m| m.len()),
		new.as_mapping().map(|m| m.len()),
		"len after a position"
	);
}

#[test]
fn number_key_written_by_value_is_read_by_position() {
	let (mut old, mut new) = both("{}");
	old[Old::from(1u64)] = Old::from(2u64);
	new[Value::from(1u64)] = Value::from(2u64);
	assert_eq!(
		format!("{:?}", old.get(1_usize)),
		format!("{:?}", new.get(1_usize)),
		"get by position"
	);
	assert_eq!(
		format!("{:?}", old.get(Old::from(1u64))),
		format!("{:?}", new.get(Value::from(1u64))),
		"get by value"
	);
}

#[test]
fn integer_key_is_not_a_float_key_through_the_index() {
	let (mut old, mut new) = both("{}");
	old[1_usize] = Old::from(2u64);
	new[1_usize] = Value::from(2u64);
	assert_eq!(
		format!("{:?}", old.get(Old::from(1u64))),
		format!("{:?}", new.get(Value::from(1u64))),
		"integer 1"
	);
	assert_eq!(
		format!("{:?}", old.get(Old::from(1.0f64))),
		format!("{:?}", new.get(Value::from(1.0f64))),
		"float 1.0"
	);
}

#[test]
fn mapping_key_is_read_in_another_order() {
	let (old_key, new_key) = both("{a: 1, b: 2}");
	let (old_other, new_other) = both("{b: 2, a: 1}");
	let (mut old, mut new) = both("{}");
	old[old_key] = Old::from("v");
	new[new_key] = Value::from("v");
	assert_eq!(
		format!("{:?}", old.get(old_other)),
		format!("{:?}", new.get(new_other)),
		"read with the entries in another order"
	);
}
