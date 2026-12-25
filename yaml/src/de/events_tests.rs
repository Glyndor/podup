use super::*;
use crate::document::Loader;

/// The document of `input`, read with the default limits.
fn document(input: &str) -> Document {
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
