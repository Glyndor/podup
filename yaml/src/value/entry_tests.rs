use super::*;
use crate::differential::value_mirror::{both, panic_text, Old};
use crate::number::Number;

/// A mapping parsed from `text`, in both types.
fn mapping_pair(text: &str) -> (yaml_serde::Mapping, Mapping) {
	match both(text) {
		(Old::Mapping(old), Value::Mapping(new)) => (old, new),
		_ => panic!("{text} is not a mapping"),
	}
}

fn string(text: &str) -> Value {
	Value::String(text.to_string())
}

fn number(value: u64) -> Value {
	Value::Number(Number::from(value))
}

#[test]
fn occupied_keeps_the_stored_key() {
	let (mut old, mut new) = mapping_pair("{0.0: a}");
	assert_eq!(
		format!("{:?}", old.entry(Old::from(-0.0f64)).key()),
		format!(
			"{:?}",
			new.entry(Value::Number(Number::from(-0.0f64))).key()
		)
	);
	assert_eq!(format!("{old:?}"), format!("{new:?}"));
}

#[test]
fn or_insert_on_present_and_absent() {
	let (mut old, mut new) = mapping_pair("{a: 1, b: 2}");
	assert_eq!(
		format!("{:?}", old.entry(Old::from("a")).or_insert(Old::from(9u64))),
		format!("{:?}", new.entry(string("a")).or_insert(number(9)))
	);
	assert_eq!(
		format!("{:?}", old.entry(Old::from("z")).or_insert(Old::from(9u64))),
		format!("{:?}", new.entry(string("z")).or_insert(number(9)))
	);
	assert_eq!(format!("{old:?}"), format!("{new:?}"));
}

#[test]
fn or_insert_with_runs_only_when_absent() {
	let (mut old, mut new) = mapping_pair("{a: 1, b: 2}");
	let (mut old_calls, mut new_calls) = (0_u32, 0_u32);
	for key in ["a", "z"] {
		let old_value = old.entry(Old::from(key)).or_insert_with(|| {
			old_calls += 1;
			Old::from(9u64)
		});
		let old_text = format!("{old_value:?}");
		let new_value = new.entry(string(key)).or_insert_with(|| {
			new_calls += 1;
			number(9)
		});
		assert_eq!(old_text, format!("{new_value:?}"), "key {key}");
	}
	assert_eq!(old_calls, new_calls);
	assert_eq!(old_calls, 1);
	assert_eq!(format!("{old:?}"), format!("{new:?}"));
}

#[test]
fn occupied_reads_and_writes() {
	let (mut old, mut new) = mapping_pair("{a: 1, b: 2}");
	let old_read = match old.entry(Old::from("a")) {
		yaml_serde::mapping::Entry::Occupied(mut entry) => {
			let read = format!("{:?}", entry.get());
			*entry.get_mut() = Old::Null;
			*entry.into_mut() = Old::from(5u64);
			read
		}
		yaml_serde::mapping::Entry::Vacant(_) => String::from("vacant"),
	};
	let new_read = match new.entry(string("a")) {
		Entry::Occupied(mut entry) => {
			let read = format!("{:?}", entry.get());
			*entry.get_mut() = Value::Null;
			*entry.into_mut() = number(5);
			read
		}
		Entry::Vacant(_) => String::from("vacant"),
	};
	assert_eq!(old_read, new_read);
	assert_eq!(format!("{old:?}"), format!("{new:?}"));
}

#[test]
fn vacant_key_and_insert() {
	let (mut old, mut new) = mapping_pair("{a: 1, b: 2}");
	let old_key = match old.entry(Old::from("z")) {
		yaml_serde::mapping::Entry::Vacant(entry) => {
			let key = format!("{:?}", entry.key());
			entry.insert(Old::from(7u64));
			key
		}
		yaml_serde::mapping::Entry::Occupied(_) => String::from("occupied"),
	};
	let new_key = match new.entry(string("z")) {
		Entry::Vacant(entry) => {
			let key = format!("{:?}", entry.key());
			entry.insert(number(7));
			key
		}
		Entry::Occupied(_) => String::from("occupied"),
	};
	assert_eq!(old_key, new_key);
	assert_eq!(format!("{old:?}"), format!("{new:?}"));
}

#[test]
fn dropping_a_vacant_entry_adds_nothing() {
	let (mut old, mut new) = mapping_pair("{a: 1, b: 2}");
	let _ = old.entry(Old::from("z"));
	let _ = new.entry(string("z"));
	assert_eq!(format!("{old:?}"), format!("{new:?}"));
	assert_eq!(old.len(), new.len());
}

#[test]
fn entry_arms_and_drops_as_the_old() {
	let (mut old, mut new) = (yaml_serde::Mapping::new(), Mapping::new());
	assert_eq!(
		format!("{:?}", old.entry(Old::from("z")).key()),
		format!("{:?}", new.entry(string("z")).key()),
		"Entry::key on a vacant key of an empty mapping"
	);

	let (mut old, mut new) = mapping_pair("{a: 1}");
	let old_panic = panic_text(|| {
		old.entry(Old::from("z"))
			.or_insert_with(|| panic!("the default"));
	});
	let new_panic = panic_text(|| {
		new.entry(string("z"))
			.or_insert_with(|| panic!("the default"));
	});
	assert!(old_panic.is_some(), "the old default did not panic");
	assert_eq!(old_panic, new_panic, "panicking default");
	assert_eq!(format!("{old:?}"), format!("{new:?}"), "nothing inserted");
	assert_eq!(old.len(), new.len(), "len after the panic");

	let (mut old, mut new) = mapping_pair("{0.0: a}");
	assert_eq!(
		format!(
			"{:?}",
			old.entry(Old::from(-0.0f64)).or_insert(Old::from(9u64))
		),
		format!(
			"{:?}",
			new.entry(Value::Number(Number::from(-0.0f64)))
				.or_insert(number(9))
		),
		"or_insert of an equal key"
	);
	assert_eq!(format!("{old:?}"), format!("{new:?}"), "stored key kept");

	let (mut old, mut new) = mapping_pair("{a: 1, b: 2}");
	match old.entry(Old::from("z")) {
		yaml_serde::mapping::Entry::Vacant(entry) => {
			entry.insert(Old::from(7u64));
		}
		yaml_serde::mapping::Entry::Occupied(_) => panic!("z is present"),
	}
	match new.entry(string("z")) {
		Entry::Vacant(entry) => {
			entry.insert(number(7));
		}
		Entry::Occupied(_) => panic!("z is present"),
	}
	assert_eq!(format!("{old:?}"), format!("{new:?}"), "new key last");

	let (mut old, mut new) = mapping_pair("{a: 1}");
	let _ = old.entry(Old::from("a"));
	let _ = new.entry(string("a"));
	assert_eq!(
		format!("{old:?}"),
		format!("{new:?}"),
		"dropped occupied entry"
	);
	assert_eq!(old.len(), new.len(), "len after dropping occupied");

	let (mut old, mut new) = (yaml_serde::Mapping::new(), Mapping::new());
	old.entry(Old::from("a")).or_insert(Old::from(1u64));
	new.entry(string("a")).or_insert(number(1));
	let old_again = match old.entry(Old::from("a")) {
		yaml_serde::mapping::Entry::Occupied(entry) => {
			format!("{:?} {:?}", entry.key(), entry.get())
		}
		yaml_serde::mapping::Entry::Vacant(_) => String::from("vacant"),
	};
	let new_again = match new.entry(string("a")) {
		Entry::Occupied(entry) => format!("{:?} {:?}", entry.key(), entry.get()),
		Entry::Vacant(_) => String::from("vacant"),
	};
	assert_eq!(
		old_again, new_again,
		"entry after insert on an empty mapping"
	);

	let (old, new) = mapping_pair("{1: a}");
	let (mut old, mut new) = (old, new);
	let old_kind = match old.entry(Old::from(1.0f64)) {
		yaml_serde::mapping::Entry::Vacant(_) => "vacant",
		yaml_serde::mapping::Entry::Occupied(_) => "occupied",
	};
	let new_kind = match new.entry(Value::Number(Number::from(1.0f64))) {
		Entry::Vacant(_) => "vacant",
		Entry::Occupied(_) => "occupied",
	};
	assert_eq!(old_kind, new_kind, "integer 1 against float 1.0");
}
