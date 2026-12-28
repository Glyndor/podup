//! The contract of the expansion ceilings: a document that would expand past a
//! ceiling is refused before any of its values is built.

use std::cell::Cell;
use std::time::{Duration, Instant};

use super::tree::BUILT;
use super::value_from_str;
use crate::error::{
	Kind, ALIAS_DOCUMENT_BYTES_EXCEEDED, EXPANSION_LIMIT_EXCEEDED, REPETITION_LIMIT_EXCEEDED,
	UNKNOWN_ANCHOR,
};
use crate::limits::Limits;
use crate::value::Value;
use serde::de::IgnoredAny;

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
fn nested_aliases_are_refused_before_building() {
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
fn laughs_are_refused_under_ten_seconds() {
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
fn alias_as_key_is_charged() {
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
fn merge_list_is_charged() {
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
fn tag_bytes_are_charged() {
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
fn tag_on_alias_is_refused_as_the_library_refuses_it() {
	let input = "a: &x 1\nb: !t *x\n";
	assert_eq!(refused_by_new(input), refused_by_old(input));
}

#[test]
fn interpolated_value_is_bounded() {
	let error = value_from_str(&laughs(), Limits::compose()).expect_err("refused");
	assert_eq!(error.kind(), Kind::Limit);
}

#[test]
fn budget_boundaries() {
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
fn expanded_nodes_charge_the_document_own_nodes_and_the_replays() {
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

/// A document whose aliases expand to a hundred million nodes, read by the
/// node path under the compose limits.
fn expanding_bomb() -> String {
	let mut bomb = String::from("a: &a [x");
	bomb.push_str(&",x".repeat(99));
	bomb.push_str("]\n");
	let names = ["b", "c", "d"];
	let prev = ["a", "b", "c"];
	for (name, before) in names.iter().zip(prev) {
		let refs = vec![format!("*{before}"); 100].join(",");
		bomb.push_str(&format!("{name}: &{name} [{refs}]\n"));
	}
	bomb.push_str("e: *d\n");
	bomb
}

/// A document of 110,000 aliases, 550,007 bytes long: over the compose byte
/// ceiling of the whole document.
fn long_aliased_document() -> String {
	format!("- &x 1\n{}", "- *x\n".repeat(110_000))
}

#[test]
fn node_path_refuses_an_expanding_value_under_compose() {
	let error = crate::de::node_from_str::<Value>(&expanding_bomb(), Limits::compose())
		.expect_err("refused");
	assert!(
		error.to_string().starts_with(EXPANSION_LIMIT_EXCEEDED),
		"{error}"
	);
}

#[test]
fn node_path_refuses_a_long_aliased_document_under_compose() {
	let error = crate::de::node_from_str::<Value>(&long_aliased_document(), Limits::compose())
		.expect_err("refused");
	assert!(
		error.to_string().starts_with(ALIAS_DOCUMENT_BYTES_EXCEEDED),
		"{error}"
	);
}

/// The node path charges the expansion even for a visitor that builds
/// nothing, so `IgnoredAny` is refused there; `ignored_from_str` reads nothing
/// of the document and accepts it.
#[test]
fn ignored_any_is_refused_on_the_node_path_and_accepted_by_ignored_from_str() {
	let bomb = expanding_bomb();
	let error = crate::de::node_from_str::<IgnoredAny>(&bomb, Limits::compose())
		.expect_err("the node path refuses it");
	assert!(
		error.to_string().starts_with(EXPANSION_LIMIT_EXCEEDED),
		"{error}"
	);
	crate::de::ignored_from_str(&bomb, Limits::compose()).expect("ignored_from_str accepts it");
}

/// A document whose ignored field `junk` holds an alias that contains itself,
/// followed by the field `keep` read into the struct.
fn junk_then(keep: &str) -> String {
	format!("junk: &x [*x]\nkeep: {keep}\n")
}

/// The aliases of `keep` after its anchored value, `count` times.
fn replays(count: usize) -> String {
	vec!["*a"; count].join(", ")
}

#[allow(dead_code)]
#[derive(Debug, serde::Deserialize)]
struct KeepNumbers {
	keep: Vec<Vec<i64>>,
}

#[allow(dead_code)]
#[derive(Debug, serde::Deserialize)]
struct KeepStrings {
	keep: Vec<String>,
}

/// The ignored `junk` does not charge the node expansion of `keep`: forty
/// replays of an eleven-node sequence are refused under three hundred nodes.
#[test]
fn ignored_recursive_alias_does_not_hide_the_node_expansion_of_a_read_field() {
	let keep = format!("[&a [1, 2, 3, 4, 5, 6, 7, 8, 9, 10], {}]", replays(40));
	let limits = Limits {
		expanded_nodes: Some(300),
		..Limits::default()
	};
	let error =
		crate::de::node_from_str::<KeepNumbers>(&junk_then(&keep), limits).expect_err("refused");
	assert_eq!(error.kind(), Kind::Limit);
	assert!(
		error.to_string().starts_with(EXPANSION_LIMIT_EXCEEDED),
		"{error}"
	);
}

/// The ignored `junk` does not hide the byte expansion of `keep`: forty replays
/// of a ten-byte scalar are refused under one hundred bytes.
#[test]
fn ignored_recursive_alias_does_not_hide_the_byte_expansion_of_a_read_field() {
	let keep = format!("[&s bbbbbbbbbb, {}]", replays(40).replace("*a", "*s"));
	let limits = Limits {
		expanded_bytes: Some(100),
		..Limits::default()
	};
	let error =
		crate::de::node_from_str::<KeepStrings>(&junk_then(&keep), limits).expect_err("refused");
	assert_eq!(error.kind(), Kind::Limit);
	assert!(
		error.to_string().starts_with(EXPANSION_LIMIT_EXCEEDED),
		"{error}"
	);
}

/// A recursive alias in an ignored field stays acceptable, and a small read
/// field under the same ceiling is still read.
#[test]
fn ignored_recursive_alias_is_still_read_when_the_read_field_is_small() {
	let limits = Limits {
		expanded_nodes: Some(300),
		..Limits::default()
	};
	let keep = junk_then("[&a [1, 2], *a]");
	let value = crate::de::node_from_str::<KeepNumbers>(&keep, limits).expect("read");
	assert_eq!(value.keep, vec![vec![1, 2], vec![1, 2]]);
}

/// An unknown alias in a field that is read is refused where it always was.
#[test]
fn unknown_alias_in_a_read_field_is_refused_at_its_place() {
	let input = junk_then("[*nope]");
	let error =
		crate::de::node_from_str::<KeepNumbers>(&input, Limits::default()).expect_err("refused");
	assert!(error.to_string().starts_with(UNKNOWN_ANCHOR), "{error}");
	assert_eq!(error.location().map(|at| at.line()), Some(2));
}

#[test]
fn a_syntax_error_is_kept_when_the_expansion_budget_would_refuse_the_collection() {
	let input = "a: [1\n";
	let limits = crate::limits::Limits {
		expanded_nodes: Some(2),
		..crate::limits::Limits::default()
	};
	let error = value_from_str(input, limits).expect_err("refused");
	let old = yaml_serde::from_str::<yaml_serde::Value>(input).expect_err("refused");
	assert_eq!(error.to_string(), old.to_string());
}
