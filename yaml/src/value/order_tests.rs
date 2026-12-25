use super::*;
use crate::differential::value_mirror::{both, Old};
use crate::number::Number;
use crate::value::{Tag, TaggedValue};

const TEXTS: &[&str] = &[
	"null",
	"false",
	"true",
	"-1",
	"0",
	"1",
	"-1.0",
	"0.0",
	"-0.0",
	"1.0",
	".inf",
	"-.inf",
	".nan",
	"\"\"",
	"a",
	"b",
	"[]",
	"[1]",
	"[1, 2]",
	"[.nan]",
	"{}",
	"{a: 1}",
	"{a: 2}",
	"{b: 1}",
	"{a: 1, b: 2}",
	"{b: 2, a: 1}",
	"{1: a, a: 1}",
	"{{a: 1, b: 2}: x}",
	"{{b: 2, a: 1}: x}",
	"{[1]: a, [0]: b}",
	"!x a",
	"!y a",
	"!x b",
	"[!x 1]",
	"{!x k: 1, k: 2}",
	"{a: .nan}",
];

fn pairs() -> Vec<(Old, Value)> {
	TEXTS.iter().map(|text| both(text)).collect()
}

#[test]
fn every_pair_orders_as_before() {
	let pairs = pairs();
	for (old_a, new_a) in &pairs {
		for (old_b, new_b) in &pairs {
			let pair = format!("{old_a:?} and {old_b:?}");
			assert_eq!(
				format!("{:?}", old_a.partial_cmp(old_b)),
				format!("{:?}", new_a.partial_cmp(new_b)),
				"partial_cmp of {pair}"
			);
			assert_eq!(old_a < old_b, new_a < new_b, "< of {pair}");
			assert_eq!(old_a <= old_b, new_a <= new_b, "<= of {pair}");
		}
	}
}

#[test]
fn mappings_and_tagged_values_alone() {
	let pairs = pairs();
	let mappings: Vec<(yaml_serde::Mapping, Mapping)> = pairs
		.iter()
		.filter_map(|(old, new)| match (old, new) {
			(Old::Mapping(old), Value::Mapping(new)) => Some((old.clone(), new.clone())),
			_ => None,
		})
		.collect();
	assert!(mappings.len() > 1, "the texts hold mappings");
	for (old_a, new_a) in &mappings {
		for (old_b, new_b) in &mappings {
			assert_eq!(
				format!("{:?}", old_a.partial_cmp(old_b)),
				format!("{:?}", new_a.partial_cmp(new_b)),
				"mappings {old_a:?} and {old_b:?}"
			);
		}
	}
	let tagged: Vec<(yaml_serde::value::TaggedValue, TaggedValue)> = pairs
		.iter()
		.filter_map(|(old, new)| match (old, new) {
			(Old::Tagged(old), Value::Tagged(new)) => Some(((**old).clone(), (**new).clone())),
			_ => None,
		})
		.collect();
	assert!(tagged.len() > 1, "the texts hold tagged values");
	for (old_a, new_a) in &tagged {
		for (old_b, new_b) in &tagged {
			assert_eq!(
				format!("{:?}", old_a.partial_cmp(old_b)),
				format!("{:?}", new_a.partial_cmp(new_b)),
				"tagged {old_a:?} and {old_b:?}"
			);
		}
	}
}

/// A value of `depth` sequences around `leaf`, in both types.
fn nest_sequence(depth: usize, leaf: u64) -> (Old, Value) {
	let mut out = (Old::from(leaf), Value::Number(Number::from(leaf)));
	for _ in 0..depth {
		out = (Old::Sequence(vec![out.0]), Value::Sequence(vec![out.1]));
	}
	out
}

/// A value of `depth` mappings with key `k` around `leaf`, in both types.
fn nest_mapping(depth: usize, leaf: u64) -> (Old, Value) {
	let mut out = (Old::from(leaf), Value::Number(Number::from(leaf)));
	for _ in 0..depth {
		let mut old = yaml_serde::Mapping::new();
		old.insert(Old::from("k"), out.0);
		let mut new = Mapping::new();
		new.insert(Value::String("k".to_string()), out.1);
		out = (Old::Mapping(old), Value::Mapping(new));
	}
	out
}

#[test]
fn deep_values_order() {
	for depth in [127, 128, 129] {
		std::thread::Builder::new()
			.stack_size(2 * 1024 * 1024)
			.spawn(move || {
				let (old_a, new_a) = nest_sequence(depth, 1);
				let (old_b, new_b) = nest_sequence(depth, 2);
				assert_eq!(
					format!("{:?}", old_a.partial_cmp(&old_b)),
					format!("{:?}", new_a.partial_cmp(&new_b)),
					"sequences at depth {depth}"
				);
				let (old_c, new_c) = nest_mapping(depth, 1);
				let (old_d, new_d) = nest_mapping(depth, 2);
				assert_eq!(
					format!("{:?}", old_c.partial_cmp(&old_d)),
					format!("{:?}", new_c.partial_cmp(&new_d)),
					"mappings at depth {depth}"
				);
			})
			.expect("the thread starts")
			.join()
			.expect("the thread does not panic");
	}
}

fn mapping_pair(text: &str) -> (yaml_serde::Mapping, Mapping) {
	match both(text) {
		(Old::Mapping(old), Value::Mapping(new)) => (old, new),
		_ => panic!("{text} is not a mapping"),
	}
}

/// The order and the equality of two mappings, as the old type gives them.
fn compare_mappings(
	old_a: &yaml_serde::Mapping,
	new_a: &Mapping,
	old_b: &yaml_serde::Mapping,
	new_b: &Mapping,
	what: &str,
) {
	assert_eq!(
		format!("{:?}", old_a.partial_cmp(old_b)),
		format!("{:?}", new_a.partial_cmp(new_b)),
		"{what}: partial_cmp"
	);
	assert_eq!(old_a < old_b, new_a < new_b, "{what}: <");
	assert_eq!(old_a <= old_b, new_a <= new_b, "{what}: <=");
	assert_eq!(old_a == old_b, new_a == new_b, "{what}: ==");
}

/// The order and the equality of two values, as the old type gives them.
fn compare_values(old_a: &Old, new_a: &Value, old_b: &Old, new_b: &Value, what: &str) {
	assert_eq!(
		format!("{:?}", old_a.partial_cmp(old_b)),
		format!("{:?}", new_a.partial_cmp(new_b)),
		"{what}: partial_cmp"
	);
	assert_eq!(old_a < old_b, new_a < new_b, "{what}: <");
	assert_eq!(old_a <= old_b, new_a <= new_b, "{what}: <=");
	assert_eq!(old_a == old_b, new_a == new_b, "{what}: ==");
}

fn tagged_pair(tag: &str, text: &str) -> (Old, Value) {
	(
		Old::Tagged(Box::new(yaml_serde::value::TaggedValue {
			tag: yaml_serde::value::Tag::new(tag),
			value: Old::from(text),
		})),
		Value::Tagged(Box::new(TaggedValue {
			tag: Tag::new(tag),
			value: Value::from(text),
		})),
	)
}

#[test]
fn equal_mappings_in_another_order_compare_alike() {
	let (old_a, new_a) = mapping_pair("{b: 1, a: 2}");
	let (old_b, new_b) = mapping_pair("{a: 2, b: 1}");
	compare_mappings(&old_a, &new_a, &old_b, &new_b, "entries in another order");
	let (old_x, new_x) = both("{b: 1, a: 2}");
	let (old_y, new_y) = both("{a: 2, b: 1}");
	compare_values(&old_x, &new_x, &old_y, &new_y, "values in another order");
	let (old_x, new_x) = both("{a: {b: 1, c: 2}}");
	let (old_y, new_y) = both("{a: {c: 2, b: 1}}");
	compare_values(&old_x, &new_x, &old_y, &new_y, "nested in another order");
	let (old_a, new_a) = mapping_pair("{1: a, [1]: b}");
	let (old_b, new_b) = mapping_pair("{[1]: b, 1: a}");
	compare_mappings(&old_a, &new_a, &old_b, &new_b, "number and sequence keys");
}

#[test]
fn nan_and_numbers_order_as_the_old() {
	let (old_a, new_a) = mapping_pair("{a: .nan}");
	let (old_b, new_b) = mapping_pair("{a: 1.0}");
	compare_mappings(&old_a, &new_a, &old_b, &new_b, "NaN value against 1.0");
	let (old_a, new_a) = mapping_pair("{.nan: 1}");
	let (old_b, new_b) = mapping_pair("{1.0: 1}");
	compare_mappings(&old_a, &new_a, &old_b, &new_b, "NaN key against 1.0");
	let (old_x, new_x) = both(".nan");
	let (old_y, new_y) = both("1.0");
	compare_values(&old_x, &new_x, &old_y, &new_y, "NaN against 1.0");
	let (old_x, new_x) = both("1.0");
	let (old_y, new_y) = both(".nan");
	compare_values(&old_x, &new_x, &old_y, &new_y, "1.0 against NaN");
}

#[test]
fn subset_and_mapping_operators_order_as_the_old() {
	let (old_a, new_a) = mapping_pair("{{a: 1}: 0}");
	let (old_b, new_b) = mapping_pair("{{a: 1}: 0, s: 1}");
	compare_mappings(
		&old_a,
		&new_a,
		&old_b,
		&new_b,
		"mapping key against a larger map",
	);
	let (old_a, new_a) = mapping_pair("{a: 1}");
	let (old_b, new_b) = mapping_pair("{a: 1, b: 2}");
	compare_mappings(&old_a, &new_a, &old_b, &new_b, "a subset");
}

#[test]
fn deep_mapping_keys_compare_alike() {
	std::thread::Builder::new()
		.stack_size(2 * 1024 * 1024)
		.spawn(|| {
			let (old_1, new_1) = nest_sequence(129, 1);
			let (old_2, new_2) = nest_sequence(129, 2);
			let mut old_a = yaml_serde::Mapping::new();
			old_a.insert(old_1.clone(), Old::from("a"));
			old_a.insert(old_2.clone(), Old::from("b"));
			let mut old_b = yaml_serde::Mapping::new();
			old_b.insert(old_2, Old::from("b"));
			old_b.insert(old_1, Old::from("a"));
			let mut new_a = Mapping::new();
			new_a.insert(new_1.clone(), Value::from("a"));
			new_a.insert(new_2.clone(), Value::from("b"));
			let mut new_b = Mapping::new();
			new_b.insert(new_2, Value::from("b"));
			new_b.insert(new_1, Value::from("a"));
			compare_mappings(&old_a, &new_a, &old_b, &new_b, "deep keys in another order");
		})
		.expect("the thread starts")
		.join()
		.expect("the thread does not panic");
}

#[test]
fn deep_tagged_values_compare_alike() {
	std::thread::Builder::new()
		.stack_size(2 * 1024 * 1024)
		.spawn(|| {
			let (old_s, new_s) = nest_sequence(129, 5);
			let old_t = Old::Tagged(Box::new(yaml_serde::value::TaggedValue {
				tag: yaml_serde::value::Tag::new("x"),
				value: old_s.clone(),
			}));
			let new_t = Value::Tagged(Box::new(TaggedValue {
				tag: Tag::new("x"),
				value: new_s.clone(),
			}));
			let old_u = Old::Tagged(Box::new(yaml_serde::value::TaggedValue {
				tag: yaml_serde::value::Tag::new("x"),
				value: old_s,
			}));
			let new_u = Value::Tagged(Box::new(TaggedValue {
				tag: Tag::new("x"),
				value: new_s,
			}));
			compare_values(&old_t, &new_t, &old_u, &new_u, "deep tagged");
		})
		.expect("the thread starts")
		.join()
		.expect("the thread does not panic");
}

#[test]
fn tag_spellings_compare_alike() {
	let (old_x, new_x) = tagged_pair("x", "a");
	let (old_y, new_y) = tagged_pair("!x", "a");
	compare_values(&old_x, &new_x, &old_y, &new_y, "x against !x");
}

#[test]
fn strings_order_bytewise_as_the_old() {
	let (old_x, new_x) = both("\"é\"");
	let (old_y, new_y) = both("\"z\"");
	compare_values(&old_x, &new_x, &old_y, &new_y, "é against z");
}

#[test]
fn nested_mapping_values_of_different_content_order_as_the_old() {
	let (old_a, new_a) = both("{a: {b: 1}}");
	let (old_b, new_b) = both("{a: {b: 2}}");
	compare_values(&old_a, &new_a, &old_b, &new_b, "nested value 1 against 2");
	let (old_x, new_x) = mapping_pair("{a: {b: 1}}");
	let (old_y, new_y) = mapping_pair("{a: {b: 2}}");
	compare_mappings(&old_x, &new_x, &old_y, &new_y, "mapping of nested values");
}
