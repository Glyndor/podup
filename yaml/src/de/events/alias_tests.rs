//! The charges of the expansion budget for each kind of node: what a
//! collection, a tag, a scalar, an alias and the empty document cost.

use super::tests::document;
use super::*;
use crate::document::Loader;
use crate::error::EXPANSION_LIMIT_EXCEEDED;

fn limited(nodes: Option<usize>, bytes: Option<usize>) -> Limits {
	Limits {
		expanded_nodes: nodes,
		expanded_bytes: bytes,
		..Limits::default()
	}
}

#[test]
fn p1_a_mapping_of_two_pairs_costs_exactly_five_nodes_and_its_end_is_free() {
	let document = document("a: 1\nb: 2\n");
	let limits = limited(Some(5), None);
	let mut events = Events::new(&document, &limits).with_budget(Budget::new(&limits));
	for _ in 0..6 {
		events.read().expect("within five nodes");
	}
	let limits = limited(Some(4), None);
	let mut events = Events::new(&document, &limits).with_budget(Budget::new(&limits));
	for _ in 0..4 {
		events.read().expect("within four nodes");
	}
	let error = events.read().expect_err("the fifth node is refused");
	assert!(
		error.to_string().starts_with(EXPANSION_LIMIT_EXCEEDED),
		"{error}"
	);
	let (node, _) = events.peek().expect("the scalar is still next");
	assert!(matches!(node, Node::Scalar { value, .. } if &**value == "2"));
}

#[test]
fn p2_an_alias_node_is_free_and_the_next_read_is_the_end() {
	let document = document("a: &x 1\nb: *x\n");
	let limits = limited(Some(4), None);
	let mut events = Events::new(&document, &limits).with_budget(Budget::new(&limits));
	for _ in 0..4 {
		events.read().expect("the first four nodes");
	}
	let (node, _) = events.read().expect("the alias costs nothing");
	assert!(matches!(node, Node::Alias(_)));
	let (node, _) = events.read().expect("the mapping end costs nothing");
	assert!(matches!(node, Node::MappingEnd));
	let error = events.read().expect_err("no node is left");
	assert_eq!(error.to_string(), "EOF while parsing a value");
}

#[test]
fn p3_replaying_an_anchor_is_charged_at_the_anchor_mark() {
	let input = "a: &x 1\nb: *x\n";
	for (nodes, accepted) in [(4, false), (5, true)] {
		let document = document(input);
		let limits = limited(Some(nodes), None);
		let mut events = Events::new(&document, &limits).with_budget(Budget::new(&limits));
		for _ in 0..4 {
			events.read().expect("the first four nodes");
		}
		let (node, _) = events.read().expect("the alias");
		let Node::Alias(id) = *node else {
			panic!("an alias is expected");
		};
		let outcome = events.replay(id, |events| events.read().map(|_| ()));
		assert_eq!(outcome.is_ok(), accepted, "nodes {nodes}");
		if let Err(error) = outcome {
			assert!(
				error.to_string().starts_with(EXPANSION_LIMIT_EXCEEDED),
				"{error}"
			);
			assert!(error.to_string().contains("line 1 column 4"), "{error}");
		}
	}
}

#[test]
fn p4_a_local_tag_is_charged_by_its_name_length_and_two_nodes() {
	let input = "a: !abc v\n";
	let document = document(input);
	let limits = limited(Some(5), None);
	let mut events = Events::new(&document, &limits).with_budget(Budget::new(&limits));
	for _ in 0..3 {
		events
			.read()
			.expect("the mapping, the key and the tagged value");
	}
	let limits = limited(Some(4), None);
	let mut events = Events::new(&document, &limits).with_budget(Budget::new(&limits));
	events.read().expect("the mapping");
	events.read().expect("the key");
	let error = events.read().expect_err("the tagged value is refused");
	assert!(
		error.to_string().starts_with(EXPANSION_LIMIT_EXCEEDED),
		"{error}"
	);
	assert!(error.to_string().contains("line 1 column 4"), "{error}");

	let limits = limited(None, Some(5));
	let mut events = Events::new(&document, &limits).with_budget(Budget::new(&limits));
	for _ in 0..3 {
		events.read().expect("key 1 + tag name 3 + value 1 bytes");
	}
	let limits = limited(None, Some(4));
	let mut events = Events::new(&document, &limits).with_budget(Budget::new(&limits));
	events.read().expect("the mapping");
	events.read().expect("the key");
	let error = events.read().expect_err("the tagged value is refused");
	assert!(
		error.to_string().starts_with(EXPANSION_LIMIT_EXCEEDED),
		"{error}"
	);
}

#[test]
fn p5_a_global_tag_costs_nothing() {
	let document = document("a: !!str v\n");
	let limits = limited(Some(3), None);
	let mut events = Events::new(&document, &limits).with_budget(Budget::new(&limits));
	for _ in 0..3 {
		events.read().expect("the mapping, the key and the value");
	}
	let limits = limited(Some(2), None);
	let mut events = Events::new(&document, &limits).with_budget(Budget::new(&limits));
	events.read().expect("the mapping");
	events.read().expect("the key");
	assert!(events.read().is_err(), "the value is refused at two nodes");

	let limits = limited(None, Some(2));
	let mut events = Events::new(&document, &limits).with_budget(Budget::new(&limits));
	for _ in 0..3 {
		events.read().expect("key 1 + value 1 bytes, no tag bytes");
	}
	let limits = limited(None, Some(1));
	let mut events = Events::new(&document, &limits).with_budget(Budget::new(&limits));
	events.read().expect("the mapping");
	events.read().expect("the key");
	assert!(events.read().is_err(), "the value is refused at one byte");
}

#[test]
fn p6_scalar_bytes_are_counted_in_utf8_bytes_not_characters() {
	let document = document("a: €\n");
	let limits = limited(None, Some(4));
	let mut events = Events::new(&document, &limits).with_budget(Budget::new(&limits));
	for _ in 0..3 {
		events.read().expect("key 1 + euro sign 3 bytes");
	}
	let limits = limited(None, Some(3));
	let mut events = Events::new(&document, &limits).with_budget(Budget::new(&limits));
	events.read().expect("the mapping");
	events.read().expect("the key");
	let error = events.read().expect_err("the euro sign is refused");
	assert!(
		error.to_string().starts_with(EXPANSION_LIMIT_EXCEEDED),
		"{error}"
	);
	assert!(error.to_string().contains("line 1 column 4"), "{error}");
}

#[test]
fn p7_a_tagged_sequence_costs_the_same_as_a_tagged_scalar() {
	let document = document("a: !seq [1]\n");
	let limits = limited(Some(5), None);
	let mut events = Events::new(&document, &limits).with_budget(Budget::new(&limits));
	for _ in 0..3 {
		events
			.read()
			.expect("the mapping, the key and the tagged sequence");
	}
	let error = events.read().expect_err("the item is refused");
	assert!(
		error.to_string().starts_with(EXPANSION_LIMIT_EXCEEDED),
		"{error}"
	);

	let limits = limited(Some(4), None);
	let mut events = Events::new(&document, &limits).with_budget(Budget::new(&limits));
	events.read().expect("the mapping");
	events.read().expect("the key");
	let error = events.read().expect_err("the tagged sequence is refused");
	assert!(
		error.to_string().starts_with(EXPANSION_LIMIT_EXCEEDED),
		"{error}"
	);
	assert!(error.to_string().contains("line 1 column 4"), "{error}");
	let (node, _) = events.peek().expect("the sequence start is still next");
	assert!(matches!(node, Node::SequenceStart { .. }));
}

#[test]
fn p8_ignore_any_does_not_charge_the_bytes_it_skips() {
	let document = document("a: [1, 2]\nb: 3\n");
	let limits = limited(None, Some(2));
	let mut events = Events::new(&document, &limits).with_budget(Budget::new(&limits));
	events.read().expect("the mapping");
	events.read().expect("the key a: one byte");
	events.ignore_any().expect("the sequence is skipped");
	events.read().expect("the key b: the second byte");
	let error = events.read().expect_err("the value 3 is refused");
	assert!(
		error.to_string().starts_with(EXPANSION_LIMIT_EXCEEDED),
		"{error}"
	);
	assert!(error.to_string().contains("line 2 column 4"), "{error}");
}

#[test]
fn p9_the_void_node_of_an_empty_document_costs_one_node() {
	let document = Loader::new("", Limits::default())
		.next_document()
		.expect("the void document");
	let limits = limited(Some(1), None);
	let mut events = Events::new(&document, &limits).with_budget(Budget::new(&limits));
	let (node, _) = events.read().expect("one node is allowed");
	assert!(matches!(node, Node::Void));
}
