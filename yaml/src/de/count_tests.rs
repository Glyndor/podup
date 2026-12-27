use super::*;
use crate::de::{ignored_from_str, value_from_str};
use crate::document::Loader;
use crate::error::{
	Kind, END_OF_STREAM, EXPANSION_LIMIT_EXCEEDED, RECURSION_LIMIT_EXCEEDED,
	REPETITION_LIMIT_EXCEEDED,
};
use crate::limits::Limits;

const C1: &str = "a: &x [1]\nb: *x\n";

fn nodes(n: usize) -> Limits {
	Limits {
		expanded_nodes: Some(n),
		..Limits::default()
	}
}

fn bytes(n: usize) -> Limits {
	Limits {
		expanded_bytes: Some(n),
		..Limits::default()
	}
}

/// Load `input` under `limits`, then count its expansion under the same.
fn counted(input: &str, limits: Limits) -> Result<(), Error> {
	let document = Loader::new(input, limits)
		.next_document()
		.expect("a document");
	count(
		&mut Events::new(&document, &limits),
		&mut Budget::new(&limits),
	)
}

fn column_of(error: &Error) -> usize {
	error.location().expect("a location").column()
}

#[test]
fn c01_the_nodes_of_an_alias_are_counted_at_the_ceiling() {
	assert!(counted(C1, nodes(7)).is_ok());
	assert_eq!(
		counted(C1, nodes(6)).expect_err("refused").to_string(),
		"alias expansion limit exceeded at line 1 column 8"
	);
}

#[test]
fn c02_the_bytes_of_an_alias_are_counted_at_the_ceiling() {
	assert!(counted(C1, bytes(4)).is_ok());
	assert!(counted(C1, bytes(3)).is_err());
}

#[test]
fn c03_a_local_tag_costs_two_nodes_and_its_name_on_each_use() {
	let input = "a: &x !abc v\nb: *x\n";
	assert!(counted(input, nodes(9)).is_ok());
	assert!(counted(input, bytes(10)).is_ok());
	let error = counted(input, nodes(8)).expect_err("refused");
	assert!(is_expansion_limit(&error));
	assert_eq!(column_of(&error), 4);
	let error = counted(input, bytes(9)).expect_err("refused");
	assert!(is_expansion_limit(&error));
}

#[test]
fn c04_an_alias_used_as_a_key_is_counted() {
	let input = "a: &k abcd\n*k : 1\n";
	assert!(counted(input, nodes(5)).is_ok());
	assert!(counted(input, bytes(10)).is_ok());
	assert!(counted(input, nodes(4)).is_err());
	assert!(counted(input, bytes(9)).is_err());
}

#[test]
fn c05_merged_mappings_are_counted_as_replayed() {
	let input = "a: &a {k: 1}\nb: &b {j: 2}\nm: {<<: [*a, *b]}\n";
	assert!(counted(input, nodes(19)).is_ok());
	assert!(counted(input, bytes(13)).is_ok());
	assert!(counted(input, nodes(18)).is_err());
	assert!(counted(input, bytes(12)).is_err());
}

#[test]
fn c06_a_global_tag_costs_nothing() {
	let input = "a: !!str abc\n";
	assert!(counted(input, nodes(3)).is_ok());
	assert!(counted(input, bytes(4)).is_ok());
}

#[test]
fn c07_the_empty_stream_costs_one_node() {
	assert!(counted("", nodes(1)).is_ok());
	assert!(counted("", nodes(0)).is_err());
}

#[test]
fn c08_a_nested_expansion_past_the_node_ceiling_is_refused_under_compose() {
	let mut input = format!("a: &a [{}]\n", "x,".repeat(1_000));
	input.push_str(&format!("b: &b [{}]\n", "*a,".repeat(100)));
	input.push_str(&format!("c: [{}]\n", "*b,".repeat(30)));
	let error = counted(&input, Limits::compose()).expect_err("refused");
	assert!(is_expansion_limit(&error));
}

#[test]
fn c09_a_long_scalar_replayed_past_the_byte_ceiling_is_refused_under_compose() {
	let mut input = format!("a: &a {}\n", "x".repeat(100_000));
	input.push_str(&format!("b: [{}]\n", "*a,".repeat(999)));
	let error = counted(&input, Limits::compose()).expect_err("refused");
	assert!(is_expansion_limit(&error));
}

#[test]
fn c10_merges_of_a_large_mapping_are_refused_under_compose() {
	let mut input = String::from("a: &a {");
	for k in 0..1_000 {
		input.push_str(&format!("k{k}: v, "));
	}
	input.push_str("}\n");
	input.push_str(&format!("l: [{}]\n", "{<<: *a},".repeat(999)));
	let error = counted(&input, Limits::compose()).expect_err("refused");
	assert!(is_expansion_limit(&error));
}

#[test]
fn c11_sixteen_anchors_nested_ten_ways_are_refused_quickly() {
	let mut input = String::from("a0: &a0 x\n");
	for level in 1..16 {
		let aliases = vec![format!("*a{}", level - 1); 10].join(", ");
		input.push_str(&format!("a{level}: &a{level} [{aliases}]\n"));
	}
	input.push_str("z: [*a15]\n");
	let started = std::time::Instant::now();
	let error = counted(&input, Limits::compose()).expect_err("refused");
	assert!(started.elapsed() < std::time::Duration::from_secs(10));
	assert!(
		is_expansion_limit(&error) || error.to_string().starts_with(REPETITION_LIMIT_EXCEEDED),
		"{error}"
	);
}

#[test]
fn c12_a_collection_that_holds_an_alias_to_itself_is_refused_by_depth() {
	let error = counted("&a [*a]\n", Limits::default()).expect_err("refused");
	assert!(error.to_string().starts_with("recursion limit exceeded"));
}

#[test]
fn c13_an_integer_past_sixty_four_bits_is_counted_as_a_scalar() {
	assert!(counted("a: 18446744073709551616\n", Limits::compose()).is_ok());
}

#[test]
fn c14_the_node_ceiling_is_exact_for_two_replays_of_a_sequence() {
	// Root map, key, the anchored sequence and its two items: 5. Key b and its
	// sequence: 2. Each replay is its sequence and two items: 3 per replay.
	let input = "a: &a [1,2]\nb: [*a, *a]\n";
	assert!(counted(input, nodes(13)).is_ok());
	assert!(counted(input, nodes(12)).is_err());
}

#[test]
fn c15_the_byte_ceiling_is_exact_for_two_replays_of_a_scalar() {
	// The keys a and b: 2. The scalar and each of its two replays: 30.
	let input = "a: &a xxxxxxxxxx\nb: [*a, *a]\n";
	assert!(counted(input, bytes(32)).is_ok());
	assert!(counted(input, bytes(31)).is_err());
}

#[test]
fn c16_three_hundred_empty_sequences_as_siblings_are_accepted() {
	let input = format!("a: [{}]\n", "[],".repeat(300));
	assert!(counted(&input, Limits::default()).is_ok());
}

#[test]
fn c17_sixty_replays_of_a_nested_sequence_are_accepted() {
	let input = format!("a: &x [[[]]]\nb: [{}]\n", "*x,".repeat(60));
	assert!(counted(&input, Limits::default()).is_ok());
}

/// The bytes of `a: &x é` and `b: [*x]`: the key `a` is 1 byte, the scalar `é` is
/// 2, the key `b` is 1, and the replay of `é` through `*x` is 2 more. `count`
/// charges the length of each scalar value and of each replayed one, so the
/// expansion costs exactly 6 bytes.
#[test]
fn c18_an_alias_of_a_two_byte_scalar_costs_exactly_six_bytes() {
	let input = "a: &x é\nb: [*x]\n";
	let error = counted(input, bytes(5)).expect_err("refused");
	assert!(is_expansion_limit(&error));
	assert!(counted(input, bytes(6)).is_ok());
}

#[test]
fn c19_the_repetition_and_the_alias_document_size_are_not_expansion_limits() {
	let repetition = Limits {
		repetition_per_event: 0,
		..Limits::default()
	};
	let error = counted("a: &x 1\nb: *x\n", repetition).expect_err("refused");
	assert_eq!(error.to_string(), "repetition limit exceeded");
	assert!(!is_expansion_limit(&error));
	let base = "a: &x 1\nb: *x\n# ";
	let input = format!("{base}{}", "p".repeat(524_289 - base.len()));
	let error = crate::de::prepass::prepass(
		crate::reader::Reader::new(&input),
		input.len(),
		&Limits::compose(),
	)
	.expect_err("refused");
	assert_eq!(error.to_string(), "alias document size limit exceeded");
	assert!(!is_expansion_limit(&error));
}

/// `&x [*x]` holds itself. The depth ceiling refuses it where the sequence
/// starts, which is line 1 column 1, and the library in use gives the same text
/// and column.
#[test]
fn c20_a_sequence_that_holds_itself_is_refused_where_it_starts_as_the_library_does() {
	let input = "&x [*x]\n";
	let error = counted(input, Limits::default()).expect_err("refused");
	let old = yaml_serde::from_str::<yaml_serde::Value>(input).expect_err("refused");
	assert_eq!(error.to_string(), old.to_string());
	assert_eq!(column_of(&error), 1);
	assert_eq!(
		column_of(&error),
		old.location().expect("a location").column()
	);
}

/// An anchor of 6,666 small mappings replayed 100 times is past the node
/// ceiling of `Limits::compose()` when it is built, so the reading that builds
/// the values is refused. The reading that skips them builds nothing, expands
/// nothing, and is accepted.
#[test]
fn c21_a_skipped_document_is_not_charged_for_an_expansion_it_never_builds() {
	let input = format!(
		"a: &a [{}]\nb: [{}]\n",
		"{a},".repeat(6_666),
		"*a,".repeat(100)
	);
	let error = value_from_str(&input, Limits::compose()).expect_err("refused");
	assert!(is_expansion_limit(&error), "{error}");
	assert!(ignored_from_str(&input, Limits::compose()).is_ok());
}

/// A local tag on a sequence costs two nodes and its name at each use, as a tag
/// on a scalar does.
#[test]
fn c22_a_local_tag_on_a_sequence_costs_two_nodes_and_its_name() {
	let input = "a: &x !seq [1]\nb: *x\n";
	assert!(counted(input, nodes(11)).is_ok());
	assert!(counted(input, nodes(10)).is_err());
	assert!(counted(input, bytes(10)).is_ok());
	assert!(counted(input, bytes(9)).is_err());
}

#[test]
fn c23_an_alias_of_an_alias_is_counted_at_each_replay() {
	let input = "a: &x [1]\nb: &y [*x]\nc: *y\n";
	assert!(counted(input, nodes(12)).is_ok());
	assert!(counted(input, nodes(11)).is_err());
	assert!(counted(input, bytes(6)).is_ok());
	assert!(counted(input, bytes(5)).is_err());
}

#[test]
fn c24_a_scalar_is_charged_in_bytes_not_in_characters() {
	let input = "a: &a €\nb: [*a]\n";
	assert!(counted(input, bytes(8)).is_ok());
	assert!(counted(input, bytes(7)).is_err());
	assert!(counted(input, bytes(4)).is_err());
}

#[test]
fn c25_only_the_expansion_limit_is_an_expansion_limit() {
	assert!(!is_expansion_limit(&Error::limit(
		RECURSION_LIMIT_EXCEEDED,
		None
	)));
	assert!(!is_expansion_limit(&Error::limit(
		REPETITION_LIMIT_EXCEEDED,
		None
	)));
	assert!(!is_expansion_limit(&Error::value(END_OF_STREAM, None)));
	assert!(is_expansion_limit(&Error::limit(
		EXPANSION_LIMIT_EXCEEDED,
		None
	)));
}

#[test]
fn c26_a_parsed_length_is_charged_for_an_escaped_scalar() {
	let input = "a: &x \"a\\nb\"\nb: *x\n";
	assert!(counted(input, bytes(8)).is_ok());
	assert!(counted(input, bytes(7)).is_err());
}

/// Every node of the document is charged, not only the nodes an alias replays:
/// the anchored scalar and the four plain nodes around it count as well as the
/// one replay. The library in use has no ceiling to compare with.
#[test]
fn c27_the_plain_nodes_of_a_document_are_charged_with_its_aliases() {
	let input = "a: &x 1\nb: 1\nc: 1\nd: *x\n";
	assert!(counted(input, nodes(9)).is_ok());
	assert!(counted(input, nodes(8)).is_err());
}

#[test]
fn c28_the_cursor_past_the_last_node_is_the_end_error_and_no_expansion() {
	let limits = Limits::default();
	let document = Loader::new("[1]", limits)
		.next_document()
		.expect("a document");
	let mut events = Events::new(&document, &limits);
	events.read().expect("the sequence");
	events.read().expect("the item");
	let error = count(&mut events, &mut Budget::new(&limits)).expect_err("the end");
	assert_eq!(
		error.to_string(),
		"EOF while parsing a value at line 1 column 3"
	);
	assert_eq!(error.kind(), Kind::Value);
	assert!(!is_expansion_limit(&error));
}

#[test]
fn c29_a_star_inside_a_quoted_scalar_is_not_an_alias_to_charge() {
	let limits = Limits {
		expanded_nodes: Some(2),
		..Limits::default()
	};
	assert!(value_from_str("a: '*'\n", limits).is_ok());
}

#[test]
fn c30_a_stored_syntax_error_is_not_turned_into_a_limit() {
	let error = counted("a: [1\n", nodes(100)).expect_err("refused");
	assert!(!is_expansion_limit(&error));
}

/// A local tag whose handle is declared costs its resolved name, which is the
/// prefix and the suffix together: 23 bytes here, not the 3 of the suffix.
#[test]
fn c31_a_declared_local_tag_costs_its_resolved_name() {
	let input = "%TAG !e! !tag:example.com,2000:\n---\na: &x !e!foo v\nb: *x\n";
	assert!(counted(input, bytes(52)).is_ok());
	assert!(counted(input, bytes(51)).is_err());
}

/// A verbatim tag is a global tag, so it costs nothing.
#[test]
fn c32_a_verbatim_tag_costs_nothing() {
	let input = "a: &x !<tag:example.com,2000:x> v\nb: *x\n";
	assert!(counted(input, bytes(4)).is_ok());
}

/// The non-specific tag `!` is a lone bang, a local name of one byte.
#[test]
fn c33_the_non_specific_tag_is_a_local_tag_of_one_byte() {
	let input = "a: ! v\n";
	assert!(counted(input, nodes(5)).is_ok());
	assert!(counted(input, nodes(4)).is_err());
	assert!(counted(input, bytes(3)).is_ok());
	assert!(counted(input, bytes(2)).is_err());
}

#[test]
fn c34_an_empty_scalar_costs_one_node_and_no_bytes() {
	let input = "a: &x ''\nb: *x\n";
	assert!(counted(input, nodes(5)).is_ok());
	assert!(counted(input, nodes(4)).is_err());
	assert!(counted(input, bytes(2)).is_ok());
	assert!(counted(input, bytes(1)).is_err());
}

#[test]
fn c35_a_merge_of_one_alias_costs_two_nodes_and_two_bytes_more_than_an_alias() {
	let merge = "a: &a {k: 1}\nm: {<<: *a}\n";
	assert!(counted(merge, nodes(11)).is_ok());
	assert!(counted(merge, nodes(10)).is_err());
	assert!(counted(merge, bytes(8)).is_ok());
	assert!(counted(merge, bytes(7)).is_err());
	let plain = "a: &a {k: 1}\nm: *a\n";
	assert!(counted(plain, nodes(9)).is_ok());
	assert!(counted(plain, nodes(8)).is_err());
	assert!(counted(plain, bytes(6)).is_ok());
	assert!(counted(plain, bytes(5)).is_err());
}

#[test]
fn c36_three_hundred_siblings_that_merge_one_anchored_base_are_accepted() {
	let mut input = String::from("x-base: &base\n  image: busybox\n  restart: always\nservices:\n");
	for index in 0..300 {
		input.push_str(&format!("  s{index}:\n    <<: *base\n"));
	}
	assert!(counted(&input, Limits::compose()).is_ok());
}
