use super::*;
use crate::number::Number;

type Old = yaml_serde::Value;

/// The keys of the test mapping, as the old type and as ours, in insertion
/// order.
fn keys() -> Vec<(Old, Value)> {
	vec![
		(Old::from("c"), Value::String("c".to_string())),
		(Old::from(1u64), Value::Number(Number::from(1u64))),
		(Old::from(true), Value::Bool(true)),
		(Old::from("a"), Value::String("a".to_string())),
		(Old::from(1.0f64), Value::Number(Number::from(1.0f64))),
		(Old::Null, Value::Null),
	]
}

/// The same mapping in both types: keys in the order above, values `0..6`.
fn both() -> (yaml_serde::Mapping, Mapping) {
	let mut old = yaml_serde::Mapping::new();
	let mut new = Mapping::new();
	for (index, (old_key, new_key)) in keys().into_iter().enumerate() {
		let number = index as u64;
		old.insert(old_key, Old::from(number));
		new.insert(new_key, Value::Number(Number::from(number)));
	}
	(old, new)
}

/// The length and the size hint before and after one `next`.
type Sizes = [(usize, (usize, Option<usize>)); 2];

fn sizes<I: ExactSizeIterator>(mut iter: I) -> Sizes {
	let before = (iter.len(), iter.size_hint());
	let _ = iter.next();
	[before, (iter.len(), iter.size_hint())]
}

fn check_sizes(mut old: yaml_serde::Mapping, mut new: Mapping) {
	assert_eq!(sizes(old.iter()), sizes(new.iter()), "iter");
	assert_eq!(sizes(old.iter_mut()), sizes(new.iter_mut()), "iter_mut");
	assert_eq!(sizes(old.keys()), sizes(new.keys()), "keys");
	assert_eq!(sizes(old.values()), sizes(new.values()), "values");
	assert_eq!(
		sizes(old.values_mut()),
		sizes(new.values_mut()),
		"values_mut"
	);
	assert_eq!(
		sizes(old.clone().into_iter()),
		sizes(new.clone().into_iter()),
		"into_iter"
	);
}

#[test]
fn iter_in_insertion_order() {
	let (old, new) = both();
	assert_eq!(
		format!("{:?}", old.iter().collect::<Vec<_>>()),
		format!("{:?}", new.iter().collect::<Vec<_>>())
	);
	let mut old_loop = Vec::new();
	for pair in &old {
		old_loop.push(pair);
	}
	let mut new_loop = Vec::new();
	for pair in &new {
		new_loop.push(pair);
	}
	assert_eq!(format!("{old_loop:?}"), format!("{new_loop:?}"));
}

#[test]
fn into_iter_owned() {
	let (old, new) = both();
	assert_eq!(
		format!("{:?}", old.into_iter().collect::<Vec<_>>()),
		format!("{:?}", new.into_iter().collect::<Vec<_>>())
	);
}

#[test]
fn keys_values() {
	let (old, new) = both();
	assert_eq!(
		format!("{:?}", old.keys().collect::<Vec<_>>()),
		format!("{:?}", new.keys().collect::<Vec<_>>())
	);
	assert_eq!(
		format!("{:?}", old.values().collect::<Vec<_>>()),
		format!("{:?}", new.values().collect::<Vec<_>>())
	);
}

#[test]
fn iter_mut_and_values_mut_write_through() {
	let (mut old, mut new) = both();
	for (_, value) in &mut old {
		*value = Old::from(true);
	}
	for (_, value) in &mut new {
		*value = Value::Bool(true);
	}
	assert_eq!(
		format!("{:?}", old.iter().collect::<Vec<_>>()),
		format!("{:?}", new.iter().collect::<Vec<_>>())
	);

	let (mut old, mut new) = both();
	for value in old.values_mut() {
		*value = Old::Null;
	}
	for value in new.values_mut() {
		*value = Value::Null;
	}
	assert_eq!(
		format!("{:?}", old.iter().collect::<Vec<_>>()),
		format!("{:?}", new.iter().collect::<Vec<_>>())
	);

	let (mut old, mut new) = both();
	for (_, value) in old.iter_mut() {
		*value = Old::from(7u64);
	}
	for (_, value) in new.iter_mut() {
		*value = Value::Number(Number::from(7u64));
	}
	assert_eq!(
		format!("{:?}", old.iter().collect::<Vec<_>>()),
		format!("{:?}", new.iter().collect::<Vec<_>>())
	);
}

#[test]
fn len_is_exact() {
	let (old, new) = both();
	check_sizes(old, new);
}

#[test]
fn empty() {
	check_sizes(yaml_serde::Mapping::new(), Mapping::new());
}

/// Each step of an iterator: the item, the length and the size hint.
fn walk<I>(mut iter: I, steps: usize) -> Vec<String>
where
	I: ExactSizeIterator,
	I::Item: std::fmt::Debug,
{
	let mut out = Vec::new();
	for _ in 0..steps {
		out.push(format!(
			"{:?} len {} hint {:?}",
			iter.next(),
			iter.len(),
			iter.size_hint()
		));
	}
	out
}

/// A mapping of the given pairs, in both types.
fn pairs_of(text: &str) -> (yaml_serde::Mapping, Mapping) {
	match crate::differential::value_mirror::both(text) {
		(Old::Mapping(old), Value::Mapping(new)) => (old, new),
		_ => panic!("{text} is not a mapping"),
	}
}

#[test]
fn iter_mut_writes_one_slot_only() {
	let (mut old, mut new) = both();
	for (index, (_, value)) in old.iter_mut().enumerate() {
		if index == 1 {
			*value = Old::Bool(true);
		}
	}
	for (index, (_, value)) in new.iter_mut().enumerate() {
		if index == 1 {
			*value = Value::Bool(true);
		}
	}
	assert_eq!(
		format!("{:?}", old.iter().collect::<Vec<_>>()),
		format!("{:?}", new.iter().collect::<Vec<_>>())
	);
}

#[test]
fn values_mut_writes_one_slot_only() {
	let (mut old, mut new) = both();
	for (index, value) in old.values_mut().enumerate() {
		if index == 1 {
			*value = Old::Null;
		}
	}
	for (index, value) in new.values_mut().enumerate() {
		if index == 1 {
			*value = Value::Null;
		}
	}
	assert_eq!(
		format!("{:?}", old.iter().collect::<Vec<_>>()),
		format!("{:?}", new.iter().collect::<Vec<_>>())
	);
}

#[test]
fn empty_iterators_yield_nothing() {
	let (mut old, mut new) = (yaml_serde::Mapping::new(), Mapping::new());
	assert_eq!(old.iter().count(), new.iter().count(), "iter");
	assert_eq!(old.keys().count(), new.keys().count(), "keys");
	assert_eq!(old.values().count(), new.values().count(), "values");
	assert_eq!(old.iter_mut().count(), new.iter_mut().count(), "iter_mut");
	assert_eq!(
		old.values_mut().count(),
		new.values_mut().count(),
		"values_mut"
	);
	assert_eq!(
		old.clone().into_iter().count(),
		new.clone().into_iter().count(),
		"into_iter"
	);
	assert_eq!(
		new.iter().count() + new.keys().count() + new.values().count(),
		0
	);
}

#[test]
fn stepping_past_the_end_stays_none() {
	let (old, new) = both();
	assert_eq!(
		walk(old.iter(), 8),
		walk(new.iter(), 8),
		"six entries, eight steps"
	);
	assert_eq!(walk(old.keys(), 8), walk(new.keys(), 8), "keys");
	let (old, new) = pairs_of("{a: 1}");
	assert_eq!(walk(old.iter(), 3), walk(new.iter(), 3), "one entry");
	let (old, new) = (yaml_serde::Mapping::new(), Mapping::new());
	assert_eq!(walk(old.iter(), 2), walk(new.iter(), 2), "empty");
}

#[test]
fn repeated_key_keeps_first_place_last_value() {
	let (mut old, mut new) = (yaml_serde::Mapping::new(), Mapping::new());
	old.insert(Old::from("a"), Old::from(1u64));
	old.insert(Old::from("b"), Old::from(2u64));
	old.insert(Old::from("a"), Old::from(3u64));
	new.insert(Value::from("a"), Value::from(1u64));
	new.insert(Value::from("b"), Value::from(2u64));
	new.insert(Value::from("a"), Value::from(3u64));
	assert_eq!(
		format!("{:?}", old.iter().collect::<Vec<_>>()),
		format!("{:?}", new.iter().collect::<Vec<_>>())
	);
	assert_eq!(old.len(), new.len(), "len");
}

#[test]
fn non_ascii_keys_come_out_intact() {
	let (mut old, mut new) = (yaml_serde::Mapping::new(), Mapping::new());
	old.insert(Old::from("é"), Old::from(1u64));
	old.insert(Old::from("日本"), Old::from(2u64));
	new.insert(Value::from("é"), Value::from(1u64));
	new.insert(Value::from("日本"), Value::from(2u64));
	assert_eq!(
		format!("{:?}", old.keys().collect::<Vec<_>>()),
		format!("{:?}", new.keys().collect::<Vec<_>>())
	);
	assert_eq!(
		format!("{:?}", old.iter().collect::<Vec<_>>()),
		format!("{:?}", new.iter().collect::<Vec<_>>())
	);
}

#[test]
fn thousand_entries_are_walked_in_order() {
	let (mut old, mut new) = (yaml_serde::Mapping::new(), Mapping::new());
	for index in 0..1000_u64 {
		old.insert(Old::from(format!("k{index}")), Old::from(index));
		new.insert(
			Value::from(format!("k{index}")),
			Value::Number(Number::from(index)),
		);
	}
	assert_eq!(old.len(), new.len(), "len");
	assert_eq!(old.iter().size_hint(), new.iter().size_hint(), "size hint");
	assert_eq!(
		format!("{:?}", old.keys().next()),
		format!("{:?}", new.keys().next()),
		"first key"
	);
	assert_eq!(
		format!("{:?}", old.keys().last()),
		format!("{:?}", new.keys().last()),
		"last key"
	);
	assert_eq!(old.iter().count(), new.iter().count(), "count");
}

#[test]
fn reinserted_value_is_the_one_iterated() {
	let (mut old, mut new) = (yaml_serde::Mapping::new(), Mapping::new());
	old.insert(Old::from("a"), Old::from(1u64));
	old.insert(Old::from("b"), Old::from(2u64));
	old.insert(Old::from("b"), Old::from(20u64));
	new.insert(Value::from("a"), Value::from(1u64));
	new.insert(Value::from("b"), Value::from(2u64));
	new.insert(Value::from("b"), Value::from(20u64));
	assert_eq!(
		format!("{:?}", old.values().collect::<Vec<_>>()),
		format!("{:?}", new.values().collect::<Vec<_>>())
	);
	assert_eq!(old.len(), new.len(), "len");
}

#[test]
fn nested_mapping_is_written_through_iter_mut() {
	let (mut old, mut new) = pairs_of("{a: {x: 1}}");
	for (_, value) in old.iter_mut() {
		if let Old::Mapping(inner) = value {
			inner.insert(Old::from("y"), Old::from(2u64));
		}
	}
	for (_, value) in new.iter_mut() {
		if let Value::Mapping(inner) = value {
			inner.insert(Value::from("y"), Value::from(2u64));
		}
	}
	assert_eq!(
		format!("{:?}", old.iter().collect::<Vec<_>>()),
		format!("{:?}", new.iter().collect::<Vec<_>>())
	);
}
