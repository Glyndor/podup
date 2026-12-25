//! The contract of the expansion ceilings: a document that would expand past a
//! ceiling is refused before any of its values is built.

use std::cell::Cell;
use std::time::{Duration, Instant};

use super::tree::BUILT;
use super::value_from_str;
use crate::error::{Kind, EXPANSION_LIMIT_EXCEEDED, REPETITION_LIMIT_EXCEEDED};
use crate::limits::Limits;

/// Start a test with no value built on this thread.
fn reset() {
	BUILT.with(|built| built.set(0));
}

/// The number of values built on this thread since the last reset.
fn built() -> usize {
	BUILT.with(Cell::get)
}

/// Nine levels, each with ten references to the level below it.
fn laughs() -> String {
	let mut input = String::from("k0: &k0 lol\n");
	for level in 1..=9_usize {
		let previous = level.saturating_sub(1);
		let reference = format!("*k{previous},");
		input.push_str(&format!("k{level}: &k{level} [{}]\n", reference.repeat(10)));
	}
	input
}

/// The text and the place of the refusal of `input` by the library in use.
fn refused_by_old(input: &str) -> (String, Option<(usize, usize, usize)>) {
	let error = yaml_serde::from_str::<yaml_serde::Value>(input).expect_err("refused");
	(
		error.to_string(),
		error
			.location()
			.map(|at| (at.index(), at.line(), at.column())),
	)
}

/// The text and the place of the refusal of `input` by the reader.
fn refused_by_new(input: &str) -> (String, Option<(usize, usize, usize)>) {
	let error = value_from_str(input, Limits::default()).expect_err("refused");
	(
		error.to_string(),
		error
			.location()
			.map(|at| (at.index(), at.line(), at.column())),
	)
}

#[test]
fn d6_nested_aliases_are_refused_before_building() {
	reset();
	let input = format!(
		"a: &a [{}]\nb: &b [{}]\nc: [{}]\n",
		"x,".repeat(1000),
		"*a,".repeat(100),
		"*b,".repeat(30)
	);
	let error = value_from_str(&input, Limits::compose()).expect_err("refused");
	assert_eq!(error.kind(), Kind::Limit);
	assert!(
		error.to_string().starts_with(EXPANSION_LIMIT_EXCEEDED),
		"{error}"
	);
	assert_eq!(built(), 0, "a value was built");
}

#[test]
fn d6_laughs_are_refused_under_ten_seconds() {
	let started = Instant::now();
	let error = value_from_str(&laughs(), Limits::compose()).expect_err("refused");
	assert!(started.elapsed() < Duration::from_secs(10), "too slow");
	assert_eq!(error.kind(), Kind::Limit);
	assert!(
		error.to_string().starts_with(REPETITION_LIMIT_EXCEEDED)
			|| error.to_string().starts_with(EXPANSION_LIMIT_EXCEEDED),
		"{error}"
	);
}

#[test]
fn d6_alias_as_key_is_charged() {
	let input = "a: &k abcd\n*k : 1\n";
	let ten = Limits {
		expanded_bytes: Some(10),
		..Limits::default()
	};
	value_from_str(input, ten).expect("ten bytes are allowed");
	reset();
	let nine = Limits {
		expanded_bytes: Some(9),
		..Limits::default()
	};
	let error = value_from_str(input, nine).expect_err("nine bytes are not");
	assert_eq!(error.kind(), Kind::Limit);
	assert!(
		error.to_string().starts_with(EXPANSION_LIMIT_EXCEEDED),
		"{error}"
	);
	assert_eq!(built(), 0, "a value was built");
}

#[test]
fn d6_merge_list_is_charged() {
	let input = "a: &a {k: 1}\nb: &b {j: 2}\nm: {<<: [*a, *b]}\n";
	let nineteen = Limits {
		expanded_nodes: Some(19),
		..Limits::default()
	};
	value_from_str(input, nineteen).expect("nineteen nodes are allowed");
	reset();
	let eighteen = Limits {
		expanded_nodes: Some(18),
		..Limits::default()
	};
	let error = value_from_str(input, eighteen).expect_err("eighteen nodes are not");
	assert!(
		error.to_string().starts_with(EXPANSION_LIMIT_EXCEEDED),
		"{error}"
	);
	assert_eq!(built(), 0, "a value was built");
}

#[test]
fn d6_tag_bytes_are_charged() {
	reset();
	let input = format!(
		"a: &x !{} v\nb: [{}]\n",
		"t".repeat(100_000),
		"*x,".repeat(999)
	);
	let error = value_from_str(&input, Limits::compose()).expect_err("refused");
	assert_eq!(error.kind(), Kind::Limit);
	assert!(
		error.to_string().starts_with(EXPANSION_LIMIT_EXCEEDED),
		"{error}"
	);
	assert_eq!(built(), 0, "a value was built");
}

#[test]
fn d6_tag_on_alias_is_refused_as_the_library_refuses_it() {
	let input = "a: &x 1\nb: !t *x\n";
	assert_eq!(refused_by_new(input), refused_by_old(input));
}

#[test]
fn d6_interpolated_value_is_bounded() {
	let error = value_from_str(&laughs(), Limits::compose()).expect_err("refused");
	assert_eq!(error.kind(), Kind::Limit);
}

#[test]
fn d6_budget_boundaries() {
	let input = "a: &x [1]\nb: *x\n";
	let nodes = |count| Limits {
		expanded_nodes: Some(count),
		..Limits::default()
	};
	value_from_str(input, nodes(7)).expect("seven nodes are allowed");
	let error = value_from_str(input, nodes(6)).expect_err("six nodes are not");
	assert!(
		error.to_string().starts_with(EXPANSION_LIMIT_EXCEEDED),
		"{error}"
	);
	let bytes = |count| Limits {
		expanded_bytes: Some(count),
		..Limits::default()
	};
	value_from_str(input, bytes(4)).expect("four bytes are allowed");
	let error = value_from_str(input, bytes(3)).expect_err("three bytes are not");
	assert!(
		error.to_string().starts_with(EXPANSION_LIMIT_EXCEEDED),
		"{error}"
	);
}

/// The node ceiling counts the document's own nodes as well as the replays: the
/// mapping, the key `a`, the sequence and its `1` are four, the key `b` is the
/// fifth, and the alias replays the sequence and its `1` for two more.
#[test]
fn d6_expanded_nodes_charge_the_document_own_nodes_and_the_replays() {
	let input = "a: &x [1]\nb: *x\n";
	let nodes = |count| Limits {
		expanded_nodes: Some(count),
		..Limits::default()
	};
	value_from_str(input, nodes(7)).expect("seven nodes are allowed");
	let error = value_from_str(input, nodes(6)).expect_err("six nodes are not");
	assert!(
		error.to_string().starts_with(EXPANSION_LIMIT_EXCEEDED),
		"{error}"
	);
}
