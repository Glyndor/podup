use super::*;
use crate::document::Loader;
use crate::error::{
	Kind, EXPANSION_LIMIT_EXCEEDED, RECURSION_LIMIT_EXCEEDED, REPETITION_LIMIT_EXCEEDED,
};

/// The document of `input`, read with the default limits.
pub(super) fn document(input: &str) -> Document {
	Loader::new(input, Limits::default())
		.next_document()
		.expect("a document")
}

#[test]
fn e1_ignore_any_skips_a_whole_collection_and_the_next_read_is_the_end() {
	let document = document("a: [1, {b: 2}]\nc: 3\n");
	assert!(document.error().is_none());
	let mut events = Events::new(&document, &Limits::default());
	events.ignore_any().expect("skipped");
	let error = events.read().expect_err("no node is left");
	assert_eq!(error.to_string(), "EOF while parsing a value");
}

#[test]
fn e2_reading_past_a_stored_syntax_error_gives_the_error_of_the_library_in_use() {
	let input = "a: [1\n";
	let document = document(input);
	let mut events = Events::new(&document, &Limits::default());
	for _ in 0..4 {
		events.read().expect("a node");
	}
	let error = events.read().expect_err("the stored error");
	let old = yaml_serde::from_str::<yaml_serde::Value>(input).expect_err("refused");
	assert_eq!(error.to_string(), old.to_string());
}

#[test]
fn e3_ignore_any_gives_the_stored_error_of_the_library_in_use() {
	let input = "a: [1\n";
	let document = document(input);
	let mut events = Events::new(&document, &Limits::default());
	let error = events.ignore_any().expect_err("the stored error");
	let old = yaml_serde::from_str::<serde::de::IgnoredAny>(input).expect_err("refused");
	assert_eq!(error.to_string(), old.to_string());
}

#[test]
fn e4_a_replay_reads_the_anchored_node_and_the_cursor_comes_back() {
	let document = document("a: &x 1\nb: *x\n");
	let mut events = Events::new(&document, &Limits::default());
	for _ in 0..4 {
		events.read().expect("a node");
	}
	let (alias, _) = events.read().expect("the alias");
	assert!(matches!(alias, Node::Alias(0)));
	let (value, _) = events.replay(0, |events| events.read()).expect("replayed");
	assert!(matches!(value, Node::Scalar { value, .. } if &**value == "1"));
	let (end, _) = events.read().expect("the end of the mapping");
	assert!(matches!(end, Node::MappingEnd));
}

#[test]
fn e5_replays_past_the_allowance_are_refused_without_a_location() {
	let document = document("a: &x 1\nb: *x\n");
	let limits = Limits {
		repetition_per_event: 1,
		..Limits::default()
	};
	let mut events = Events::new(&document, &limits);
	for _ in 0..6 {
		events.replay(0, |_| Ok(())).expect("within the allowance");
	}
	let error = events
		.replay(0, |_| Ok(()))
		.expect_err("over the allowance");
	assert_eq!(error.to_string(), "repetition limit exceeded");
	assert!(error.location().is_none());
}

#[test]
fn e6_the_depth_ceiling_is_refused_at_the_collection_that_passes_it() {
	let document = Document::default();
	let mut events = Events::new(&document, &Limits::default());
	for _ in 0..128 {
		events.enter(Mark::default()).expect("within the depth");
	}
	let mark = Mark {
		index: 2,
		line: 0,
		column: 2,
	};
	let error = events.enter(mark).expect_err("over the depth");
	assert_eq!(
		error.to_string(),
		"recursion limit exceeded at line 1 column 3"
	);
}

#[test]
fn e7_ignore_any_skips_a_thousand_nested_flow_collections() {
	let input = format!("{}{}\n", "[".repeat(1_000), "]".repeat(1_000));
	let document = document(&input);
	assert!(document.error().is_none());
	let mut events = Events::new(&document, &Limits::default());
	events.ignore_any().expect("skipped");
	assert!(yaml_serde::from_str::<serde::de::IgnoredAny>(&input).is_ok());
}

#[test]
fn e8_ignore_any_skips_a_collection_that_holds_an_alias_to_itself() {
	let input = "&a [*a]\n";
	let document = document(input);
	assert!(document.error().is_none());
	let mut events = Events::new(&document, &Limits::default());
	events.ignore_any().expect("skipped");
	assert!(yaml_serde::from_str::<serde::de::IgnoredAny>(input).is_ok());
}

/// Read `count` nodes of `document`, and give back the events positioned after them.
fn read_n<'d>(events: &mut Events<'d>, count: usize) {
	for _ in 0..count {
		events.read().expect("a node");
	}
}

#[test]
fn r01_a_replay_that_fails_leaves_the_cursor_after_the_alias() {
	let document = document("a: &x 1\nb: *x\n");
	let mut events = Events::new(&document, &Limits::default());
	read_n(&mut events, 5);
	let error = events
		.replay(0, |_| Err::<(), Error>(Error::value("boom", None)))
		.expect_err("the visit fails");
	assert_eq!(error.to_string(), "boom");
	assert!(matches!(events.read(), Ok((Node::MappingEnd, _))));
}

#[test]
fn r02_ignore_any_skips_the_value_of_a_key_and_no_more() {
	let document = document("a: [1, 2]\nb: 3\n");
	let mut events = Events::new(&document, &Limits::default());
	read_n(&mut events, 2);
	events.ignore_any().expect("skipped");
	match events.read() {
		Ok((Node::Scalar { value, .. }, _)) => assert_eq!(&**value, "b"),
		other => panic!("{other:?}"),
	}
}

#[test]
fn r03_a_replay_visit_reads_the_anchored_node_itself() {
	let document = document("a: &x [1, 2]\nb: *x\n");
	let mut events = Events::new(&document, &Limits::default());
	read_n(&mut events, 8);
	let node = events
		.replay(0, |events| events.read().map(|(node, _)| node.clone()))
		.expect("replayed");
	assert!(matches!(node, Node::SequenceStart { .. }));
	assert!(matches!(events.read(), Ok((Node::MappingEnd, _))));
}

#[test]
fn r04_a_replay_gives_back_no_depth_to_the_jump() {
	let document = document("a: &x 1\nb: *x\n");
	let limits = Limits {
		depth: 1,
		..Limits::default()
	};
	let mut events = Events::new(&document, &limits);
	read_n(&mut events, 4);
	events.enter(Mark::default()).expect("the first level");
	let error = events
		.replay(0, |events| events.enter(Mark::default()))
		.expect_err("refused");
	assert!(error.to_string().starts_with(RECURSION_LIMIT_EXCEEDED));
}

#[test]
fn r05_an_unknown_anchor_gives_no_location_and_no_move() {
	let document = document("a: &x 1\nb: *x\n");
	let mut events = Events::new(&document, &Limits::default());
	read_n(&mut events, 4);
	let error = events.replay(9, |_| Ok(())).expect_err("unknown");
	assert_eq!(error.to_string(), UNKNOWN_ANCHOR);
	assert!(error.location().is_none());
	assert!(matches!(events.read(), Ok((Node::Alias(0), _))));
}

#[test]
fn r06_leave_frees_exactly_one_level() {
	let document = document("a: 1\n");
	let mut events = Events::new(&document, &Limits::default());
	for _ in 0..128 {
		events.enter(Mark::default()).expect("a level");
	}
	events.leave();
	events.enter(Mark::default()).expect("the freed level");
	let error = events.enter(Mark::default()).expect_err("refused");
	assert!(error.to_string().starts_with(RECURSION_LIMIT_EXCEEDED));
}

#[test]
fn r07_ignore_any_on_an_alias_consumes_only_that_node() {
	let document = document("a: &x [1, 2]\nb: *x\n");
	let mut events = Events::new(&document, &Limits::default());
	read_n(&mut events, 7);
	events.ignore_any().expect("skipped");
	assert!(matches!(events.read(), Ok((Node::MappingEnd, _))));
}

#[test]
fn r08_ignore_any_on_a_document_without_nodes_is_the_end_error() {
	let document = Document::default();
	let mut events = Events::new(&document, &Limits::default());
	let error = events.ignore_any().expect_err("no node");
	assert_eq!(error.to_string(), END_OF_STREAM);
}

#[test]
fn r09_peek_does_not_move_the_cursor() {
	let document = document("a: 1\n");
	let mut events = Events::new(&document, &Limits::default());
	let first = events.peek().expect("a node");
	let second = events.peek().expect("a node");
	assert!(matches!(first.0, Node::MappingStart { .. }));
	assert_eq!(first.1.index, second.1.index);
	assert!(matches!(events.read(), Ok((Node::MappingStart { .. }, _))));
}

#[test]
fn r10_the_empty_stream_is_skipped_once_and_then_is_the_end() {
	let document = document("");
	let mut events = Events::new(&document, &Limits::default());
	events.ignore_any().expect("the void node is skipped");
	let error = events.read().expect_err("no node is left");
	assert_eq!(error.to_string(), END_OF_STREAM);
}

#[test]
fn r11_a_replay_inside_a_replay_returns_to_the_outer_alias() {
	let document = document("a: &x 1\nb: &y 2\nc: *x\n");
	let mut events = Events::new(&document, &Limits::default());
	read_n(&mut events, 7);
	let inner = events
		.replay(0, |events| {
			events.read()?;
			events.replay(1, |events| {
				events
					.read()
					.map(|(node, _)| matches!(node, Node::Scalar { value, .. } if &**value == "2"))
			})
		})
		.expect("replayed");
	assert!(inner);
	assert!(matches!(events.read(), Ok((Node::MappingEnd, _))));
}

#[test]
fn r12_a_replay_of_the_largest_anchor_id_is_unknown_and_moves_nothing() {
	let document = document("a: &x 1\nb: *x\n");
	let mut events = Events::new(&document, &Limits::default());
	read_n(&mut events, 4);
	let error = events.replay(usize::MAX, |_| Ok(())).expect_err("unknown");
	assert_eq!(error.to_string(), UNKNOWN_ANCHOR);
	assert!(matches!(events.read(), Ok((Node::Alias(0), _))));
}

#[test]
fn r13_the_allowance_of_replays_is_spent_by_an_unknown_one_too() {
	let document = document("a: &x 1\nb: *x\n");
	let limits = Limits {
		repetition_per_event: 1,
		..Limits::default()
	};
	let mut events = Events::new(&document, &limits);
	read_n(&mut events, 4);
	assert!(events.replay(9, |_| Ok(())).is_err());
	for _ in 0..5 {
		events.replay(0, |_| Ok(())).expect("within the allowance");
	}
	let error = events.replay(0, |_| Ok(())).expect_err("refused");
	assert_eq!(error.to_string(), REPETITION_LIMIT_EXCEEDED);
}

/// Visit every value under the cursor, following each alias with `replay`.
fn walk(events: &mut Events<'_>) -> Result<(), Error> {
	let (node, mark) = events.read()?;
	match node {
		Node::Alias(id) => {
			let id = *id;
			events.replay(id, walk)
		}
		Node::SequenceStart { .. } | Node::MappingStart { .. } => {
			events.enter(mark)?;
			while !matches!(events.peek()?.0, Node::SequenceEnd | Node::MappingEnd) {
				walk(events)?;
			}
			events.leave();
			events.read()?;
			Ok(())
		}
		_ => Ok(()),
	}
}

fn budget_of(nodes: usize) -> Limits {
	Limits {
		expanded_nodes: Some(nodes),
		..Limits::default()
	}
}

#[test]
fn b1_nested_aliases_are_refused_by_the_node_budget_before_the_last_value_ends() {
	let mut input = String::from("base: &b [1, 2, 3, 4, 5, 6, 7, 8, 9, 10]\n");
	input.push_str(&format!("l1: &l1 [{}]\n", ["*b"; 10].join(", ")));
	input.push_str(&format!("l2: [{}]\n", ["*l1"; 10].join(", ")));
	let document = document(&input);
	let limits = budget_of(1000);
	let mut events = Events::new(&document, &limits).with_budget(Budget::new(&limits));
	let error = walk(&mut events).expect_err("refused");
	assert_eq!(error.kind(), Kind::Limit);
	assert!(
		error.to_string().starts_with(EXPANSION_LIMIT_EXCEEDED),
		"{error}"
	);
}

#[test]
fn b2_a_refused_read_does_not_move_the_cursor() {
	let document = document("a: 1\n");
	let limits = budget_of(1);
	let mut events = Events::new(&document, &limits).with_budget(Budget::new(&limits));
	let (node, _) = events.read().expect("the mapping start");
	assert!(matches!(node, Node::MappingStart { .. }));
	let error = events.read().expect_err("the key is refused");
	assert!(
		error.to_string().starts_with(EXPANSION_LIMIT_EXCEEDED),
		"{error}"
	);
	assert_eq!(error.location().map(|at| at.line()), Some(1));
	let (node, _) = events.peek().expect("the key is still next");
	assert!(matches!(node, Node::Scalar { value, .. } if &**value == "a"));
}

#[test]
fn b3_ignore_any_is_not_charged_and_the_mapping_end_is_read_after_it() {
	let document = document("a: [1, 2, 3]\n");
	let limits = budget_of(2);
	let mut events = Events::new(&document, &limits).with_budget(Budget::new(&limits));
	events.read().expect("the mapping start");
	events.read().expect("the key");
	events
		.ignore_any()
		.expect("the sequence is skipped without a charge");
	let (node, _) = events.read().expect("the end of the mapping");
	assert!(matches!(node, Node::MappingEnd));
}

#[test]
fn b4_an_empty_document_is_refused_at_its_void_node_under_no_budget() {
	let document = Loader::new("", Limits::default())
		.next_document()
		.expect("the void document");
	let limits = budget_of(0);
	let mut events = Events::new(&document, &limits).with_budget(Budget::new(&limits));
	let error = events.read().expect_err("the void node is refused");
	assert!(
		error.to_string().starts_with(EXPANSION_LIMIT_EXCEEDED),
		"{error}"
	);
	let (node, _) = events.peek().expect("the void node is still next");
	assert!(matches!(node, Node::Void));
}
