use super::{find, Step};
use crate::error::{Error, Location, Segment};
use serde::de::Error as _;

fn key(name: &str) -> Step {
	Step::Key(name.to_string())
}

/// The line and column of the place found, both 1-based.
fn place(source: &str, steps: &[Step]) -> Option<(usize, usize)> {
	find(source, steps).map(|mark| {
		let location = Location::from(mark);
		let (line, column) = (location.line(), location.column());
		(line, column)
	})
}

#[test]
fn a_key_of_a_nested_mapping_gives_the_place_of_the_key() {
	let source = "services:\n  web:\n    ports: 3\n";
	assert_eq!(
		place(source, &[key("services"), key("web"), key("ports")]),
		Some((3, 5))
	);
}

#[test]
fn an_item_of_a_sequence_gives_the_place_of_the_item() {
	let source = "list:\n  - a\n  - b\n";
	assert_eq!(place(source, &[key("list"), Step::Index(1)]), Some((3, 5)));
}

#[test]
fn a_key_under_an_alias_gives_the_place_the_anchor_writes_it() {
	let source = "base: &b\n  x: 1\nother: *b\n";
	assert_eq!(place(source, &[key("other"), key("x")]), Some((2, 3)));
}

#[test]
fn a_key_from_a_merge_gives_the_place_the_anchor_writes_it() {
	let source = "base: &b\n  x: 1\nchild:\n  <<: *b\n  y: 2\n";
	assert_eq!(place(source, &[key("child"), key("x")]), Some((2, 3)));
}

#[test]
fn an_explicit_key_wins_over_a_merged_one() {
	let source = "base: &b\n  x: 1\nchild:\n  <<: *b\n  x: 2\n";
	assert_eq!(place(source, &[key("child"), key("x")]), Some((5, 3)));
}

#[test]
fn the_last_of_two_equal_keys_gives_the_place() {
	let source = "a:\n  k: 1\n  k: 2\n";
	assert_eq!(place(source, &[key("a"), key("k")]), Some((3, 3)));
}

#[test]
fn a_path_that_the_document_does_not_have_gives_no_place() {
	let source = "services:\n  web: {}\n";
	assert_eq!(place(source, &[key("services"), key("db")]), None);
	assert_eq!(place(source, &[key("services"), Step::Index(0)]), None);
}

#[test]
fn an_empty_path_gives_no_place() {
	assert_eq!(place("a: 1\n", &[]), None);
}

#[test]
fn a_cyclic_merge_stops_and_gives_no_place() {
	let source = "a: &a\n  <<: *a\n";
	assert_eq!(place(source, &[key("a"), key("zz")]), None);
}

#[test]
fn an_error_with_a_path_and_no_position_takes_the_place_of_its_path() {
	let error = Error::custom("expected a list")
		.within(Segment::Key("ports".to_string()))
		.within(Segment::Key("web".to_string()));
	let source = "web:\n  ports: 3\n";
	let located = error.locate(source, &[]);
	let (line, column) = located
		.location()
		.map(|at| (at.line(), at.column()))
		.expect("a place");
	assert_eq!((line, column), (2, 3));
	assert_eq!(located.path().as_deref(), Some("web.ports"));
}

#[test]
fn an_error_whose_path_is_not_in_the_text_keeps_no_place() {
	let error = Error::custom("expected a list").within(Segment::Key("ports".to_string()));
	let located = error.locate("web: 1\n", &[]);
	assert!(located.location().is_none());
	assert_eq!(located.path().as_deref(), Some("ports"));
}

#[test]
fn a_prefix_is_put_before_the_path_of_the_error() {
	let error = Error::custom("expected a list").within(Segment::Key("ports".to_string()));
	let source = "jobs:\n  nightly:\n    ports: 3\n";
	let located = error.locate(source, &[key("jobs"), key("nightly")]);
	let (line, column) = located
		.location()
		.map(|at| (at.line(), at.column()))
		.expect("a place");
	assert_eq!((line, column), (3, 5));
	assert_eq!(located.path().as_deref(), Some("ports"));
}

#[test]
fn an_error_with_an_unknown_segment_keeps_no_place() {
	let error = Error::custom("expected a list").within(Segment::Unknown);
	let located = error.locate("a: 1\n", &[]);
	assert!(located.location().is_none());
}

#[test]
fn a_key_in_two_merged_mappings_gives_the_place_in_the_first() {
	let source = "a: &a\n  x: 1\nb: &b\n  x: 2\nchild:\n  <<: [*a, *b]\n  y: 3\n";
	assert_eq!(place(source, &[key("child"), key("x")]), Some((2, 3)));
}

/// A document of `n` anchors, each merging the one before it, the first one
/// holding `v`.
fn merge_chain(n: usize) -> String {
	let mut source = String::from("k0: &a0\n  v: 1\n");
	for i in 1..=n {
		source.push_str(&format!("k{i}: &a{i}\n  <<: *a{}\n", i - 1));
	}
	source
}

#[test]
fn a_merge_chain_past_the_depth_limit_gives_no_place_and_no_panic() {
	assert_eq!(place(&merge_chain(40), &[key("k40"), key("v")]), None);
}

#[test]
fn a_merge_chain_at_the_depth_limit_is_followed_and_one_past_it_is_not() {
	assert_eq!(
		place(&merge_chain(32), &[key("k32"), key("v")]),
		Some((2, 3))
	);
	assert_eq!(place(&merge_chain(33), &[key("k33"), key("v")]), None);
}

#[test]
fn a_key_that_is_not_text_never_matches_a_name() {
	assert_eq!(place("? [a, b]\n: v\n", &[key("a")]), None);
}

#[test]
fn a_key_in_the_second_of_two_merged_mappings_gives_its_place_there() {
	let source = "a: &a\n  y: 1\nb: &b\n  x: 2\nchild:\n  <<: [*a, *b]\n  z: 3\n";
	assert_eq!(place(source, &[key("child"), key("x")]), Some((4, 3)));
}

#[test]
fn an_item_past_the_end_of_a_sequence_gives_no_place() {
	let source = "list:\n  - a\n  - b\n";
	assert_eq!(place(source, &[key("list"), Step::Index(5)]), None);
}

#[test]
fn a_text_that_does_not_read_gives_no_place() {
	assert_eq!(place("a: [\n", &[key("a")]), None);
}
