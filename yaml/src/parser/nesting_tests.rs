//! The parser reads any depth without recursion, and passes the ceilings of the
//! scanner through. The parser has no depth ceiling of its own: a visitor checks
//! depth when it walks the events.

use super::*;
use crate::limits::Limits;

/// `n` nested flow sequences: `[[[]]]`.
fn flow_sequences(n: usize) -> String {
	"[".repeat(n) + &"]".repeat(n)
}

/// `n` nested flow mappings, each with a key: `{a: {a: b}}`.
fn flow_mappings(n: usize) -> String {
	"{a: ".repeat(n) + "b" + &"}".repeat(n)
}

/// `n` nested block sequences on one line: `- - - a`.
fn block_sequences(n: usize) -> String {
	"- ".repeat(n) + "a\n"
}

/// `n` nested block mappings, each indented one column more than the last.
fn block_mappings(n: usize) -> String {
	(0..n).map(|i| format!("{}k:\n", " ".repeat(i))).collect()
}

/// The number of events of `input` read with the default limits, and the
/// message of the error that ends them, if one does. The events are counted,
/// not kept, so that a deep input costs no more than its scan.
fn run(input: &str) -> (usize, Option<String>) {
	let mut parser = Parser::new(input, Limits::default());
	let mut count = 0;
	loop {
		match parser.next_event() {
			Ok(Some(_)) => count += 1,
			Ok(None) => return (count, None),
			Err(error) => return (count, Some(error.to_string())),
		}
	}
}

#[test]
fn h1_flow_sequences_read_at_each_depth() {
	for n in [127, 128, 129] {
		assert_eq!(run(&flow_sequences(n)), (2 * n + 4, None), "depth {n}");
	}
}

#[test]
fn h2_flow_mappings_read_at_each_depth() {
	for n in [127, 128, 129] {
		assert_eq!(run(&flow_mappings(n)), (3 * n + 5, None), "depth {n}");
	}
}

#[test]
fn h3_block_sequences_read_at_each_depth() {
	for n in [127, 128, 129] {
		assert_eq!(run(&block_sequences(n)), (2 * n + 5, None), "depth {n}");
	}
}

#[test]
fn h4_block_mappings_read_at_each_depth() {
	for n in [127, 128, 129] {
		assert_eq!(run(&block_mappings(n)), (3 * n + 5, None), "depth {n}");
	}
}

#[test]
fn h4_deepest_flow_sequence_opens_every_level() {
	let events = dump(&flow_sequences(129), Limits::default());
	let opened = events
		.iter()
		.filter(|line| line.starts_with("+SEQ"))
		.count();
	assert_eq!(opened, 129);
}

#[test]
fn h5_deep_input_on_a_small_stack() {
	let results = std::thread::Builder::new()
		.stack_size(256 * 1024)
		.spawn(|| {
			let refused =
				"did not find expected node content at line 2 column 1, while parsing a flow node";
			vec![
				(run(&flow_sequences(10_000)), (20_004, None)),
				(run(&flow_mappings(10_000)), (30_005, None)),
				(run(&block_sequences(10_000)), (20_005, None)),
				(run(&"- ".repeat(10_000)), (20_005, None)),
				(run(&"? ".repeat(10_000)), (30_005, None)),
				(
					run(&"[".repeat(1 << 20)),
					(1_048_578, Some(refused.to_owned())),
				),
				(
					run(&"{".repeat(1 << 20)),
					(1_048_578, Some(refused.to_owned())),
				),
			]
		})
		.expect("the thread starts")
		.join()
		.expect("the thread finishes");
	for (got, expected) in results {
		assert_eq!(got, expected);
	}
}

#[test]
fn h6_flow_depth_of_compose_files_is_allowed_up_to_100() {
	let events = dump(&flow_sequences(100), Limits::compose());
	assert_eq!(events.len(), 204);
	assert!(events.last().is_some_and(|line| line.starts_with("-STR")));
}

#[test]
fn h7_flow_depth_of_compose_files_is_refused_at_101() {
	assert_eq!(
		dump(&flow_sequences(101), Limits::compose()),
		vec![
			"+STR 0:0:0-0:0:0".to_owned(),
			"ERR flow nesting limit exceeded at line 1 column 101 @100".to_owned(),
		]
	);
}

#[test]
fn h8_alias_limit_stops_the_second_alias() {
	let limits = Limits {
		aliases: Some(1),
		..Limits::default()
	};
	assert_eq!(
		dump("- *a\n- *b\n", limits),
		vec![
			"+STR 0:0:0-0:0:0".to_owned(),
			"+DOC 0:0:0-0:0:0".to_owned(),
			"+SEQ 0:0:0-0:0:0".to_owned(),
			"=ALI *a 0:2:2-0:4:4".to_owned(),
			"ERR alias limit exceeded at line 2 column 3 @7".to_owned(),
		]
	);
}

#[test]
fn h9_without_the_alias_limit_both_aliases_are_read() {
	assert_eq!(
		dump("- *a\n- *b\n", Limits::default()),
		vec![
			"+STR 0:0:0-0:0:0".to_owned(),
			"+DOC 0:0:0-0:0:0".to_owned(),
			"+SEQ 0:0:0-0:0:0".to_owned(),
			"=ALI *a 0:2:2-0:4:4".to_owned(),
			"=ALI *b 1:2:7-1:4:9".to_owned(),
			"-SEQ 2:0:10-2:0:10".to_owned(),
			"-DOC 2:0:10-2:0:10".to_owned(),
			"-STR 2:0:10-2:0:10".to_owned(),
		]
	);
}

#[test]
fn h10_the_stacks_grow_with_the_nesting() {
	let levels = 1_000;
	let input = "- ".repeat(levels) + "a\n";
	let mut parser = Parser::new(&input, Limits::default());
	let mut deepest_states = 0;
	let mut deepest_marks = 0;
	loop {
		deepest_states = deepest_states.max(parser.states.len());
		deepest_marks = deepest_marks.max(parser.marks.len());
		match parser.next_event() {
			Ok(Some(_)) => {}
			Ok(None) => break,
			Err(_) => break,
		}
	}
	assert!(deepest_states >= levels, "states {deepest_states}");
	assert!(deepest_marks >= levels, "marks {deepest_marks}");
}

/// The constant of the bound: the stream start, the document start and the
/// entry being read are open before any collection is.
const SLACK: usize = 2;

#[test]
fn h11_after_k_events_the_stacks_hold_at_most_k_levels() {
	let input = "- ".repeat(1_000) + "a\n";
	let mut parser = Parser::new(&input, Limits::default());
	for pulled in 1..=2_100 {
		match parser.next_event() {
			Ok(Some(_)) => {}
			_ => break,
		}
		assert!(
			parser.states.len() <= pulled + SLACK,
			"after {pulled} events: states {}",
			parser.states.len()
		);
		assert!(
			parser.marks.len() <= pulled + SLACK,
			"after {pulled} events: marks {}",
			parser.marks.len()
		);
	}
}

#[test]
fn h12_a_consumer_that_stops_at_depth_129_bounds_the_parser() {
	let input = "- ".repeat(10_000) + "a\n";
	let mut parser = Parser::new(&input, Limits::default());
	let mut opened = 0;
	while opened < 129 {
		match parser.next_event() {
			Ok(Some(event)) => {
				if matches!(event.kind, EventKind::SequenceStart { .. }) {
					opened += 1;
				}
			}
			other => panic!("the stream ends too early: {other:?}"),
		}
	}
	assert!(
		parser.states.len() <= 129 + SLACK,
		"states {}",
		parser.states.len()
	);
	assert!(
		parser.marks.len() <= 129 + SLACK,
		"marks {}",
		parser.marks.len()
	);
}

/// The open states and marks of a parser: the test-side reading of the stacks.
fn open_levels(parser: &Parser<'_>) -> (usize, usize) {
	(parser.states.len(), parser.marks.len())
}

/// Read every event of `input`, checking the stacks at each `check` event, and
/// return the kinds of the events that were checked.
fn check_stacks_at(input: &str, check: fn(&EventKind) -> bool) -> usize {
	let mut parser = Parser::new(input, Limits::default());
	let mut checked = 0;
	loop {
		match parser.next_event() {
			Ok(Some(event)) => {
				if check(&event.kind) {
					checked += 1;
					assert_eq!(open_levels(&parser), (0, 0), "after {:?}", event.kind);
				}
			}
			Ok(None) => break,
			Err(error) => panic!("no error is expected: {error}"),
		}
	}
	checked
}

#[test]
fn n01_300_sibling_block_mappings_leave_both_stacks_empty() {
	let input: String = (0..300).map(|i| format!("k{i}:\n  a: 1\n")).collect();
	let checked = check_stacks_at(&input, |kind| matches!(kind, EventKind::StreamEnd));
	assert_eq!(checked, 1);
}

#[test]
fn n02_300_sibling_flow_collections_leave_both_stacks_empty() {
	let input: String = (0..300).map(|i| format!("k{i}: {{a: [b]}}\n")).collect();
	let checked = check_stacks_at(&input, |kind| matches!(kind, EventKind::StreamEnd));
	assert_eq!(checked, 1);
}

#[test]
fn n03_both_stacks_are_empty_at_the_end_of_every_document() {
	let block: String = (0..100).map(|i| format!("k{i}:\n  a: 1\n")).collect();
	let flow: String = (0..100).map(|i| format!("k{i}: {{a: [b]}}\n")).collect();
	let input = format!("---\n{block}...\n---\n{flow}...\n---\n{block}");
	let checked = check_stacks_at(&input, |kind| {
		matches!(kind, EventKind::DocumentEnd { .. } | EventKind::StreamEnd)
	});
	assert_eq!(checked, 4);
}

#[test]
fn n04_after_an_error_nothing_follows_and_nothing_panics() {
	let mut parser = Parser::new("a: 1\n- b\n", Limits::default());
	let error = loop {
		match parser.next_event() {
			Ok(Some(_)) => {}
			Ok(None) => panic!("the stream must fail"),
			Err(error) => break error,
		}
	};
	assert_eq!(
		error.to_string(),
		"did not find expected key at line 2 column 1, while parsing a block mapping"
	);
	assert!(matches!(parser.next_event(), Ok(None)));
	assert!(matches!(parser.next_event(), Ok(None)));
}

/// `[{a: ` repeated `pairs` times and then `b`: the flow levels alternate, the
/// sequence first, and close in mirror order.
fn alternating(pairs: usize) -> String {
	"[{a: ".repeat(pairs) + "b" + &"}]".repeat(pairs)
}

#[test]
fn n05_alternating_flow_depth_130_is_read_in_mirror_order() {
	let events = dump(&alternating(65), Limits::default());
	assert_eq!(events.len(), 330);
	assert!(events.last().is_some_and(|line| line.starts_with("-STR")));
	let openers: Vec<&str> = events
		.iter()
		.filter(|line| line.starts_with("+SEQ") || line.starts_with("+MAP"))
		.map(|line| &line[..4])
		.collect();
	assert_eq!(openers.len(), 130);
	for (level, opener) in openers.iter().enumerate() {
		assert_eq!(*opener, if level % 2 == 0 { "+SEQ" } else { "+MAP" });
	}
	let closers: Vec<&str> = events
		.iter()
		.filter(|line| line.starts_with("-SEQ") || line.starts_with("-MAP"))
		.map(|line| &line[..4])
		.collect();
	assert_eq!(closers.len(), 130);
	for (closed, closer) in closers.iter().enumerate() {
		let level = 129 - closed;
		assert_eq!(*closer, if level % 2 == 0 { "-SEQ" } else { "-MAP" });
	}
}

#[test]
fn n06_alternating_flow_depth_130_leaves_both_stacks_empty() {
	let checked = check_stacks_at(&alternating(65), |kind| {
		matches!(kind, EventKind::StreamEnd)
	});
	assert_eq!(checked, 1);
}

#[test]
fn n07_compose_limit_accepts_49_pairs_and_refuses_the_101st_level() {
	let accepted = dump(&alternating(49), Limits::compose());
	assert!(accepted.last().is_some_and(|line| line.starts_with("-STR")));
	assert_eq!(
		dump(&alternating(51), Limits::compose()),
		vec![
			"+STR 0:0:0-0:0:0".to_owned(),
			"ERR flow nesting limit exceeded at line 1 column 251 @250".to_owned(),
		]
	);
}
