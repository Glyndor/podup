use super::tests::{documents, error_of, shape, with_expanded_bytes};
use crate::document::Node;
use crate::error::{Error, Kind};
use crate::limits::Limits;

#[test]
fn n01_a_stream_stops_at_the_document_whose_reading_fails() {
	let docs = documents("a: 1\n---\nb: *x\n---\nc: 3\n", Limits::default());
	assert_eq!(docs.len(), 2);
	assert_eq!(shape(&docs[0]), "+MAP,=VAL a,=VAL 1,-MAP");
	assert_eq!(
		error_of(&docs[1]),
		("unknown anchor at line 3 column 4".to_string(), 3, 4)
	);
}

#[test]
fn n02_each_document_numbers_its_anchors_from_zero() {
	let docs = documents("a: &x 1\n---\nb: &y 2\nc: *y\n", Limits::default());
	assert_eq!(docs.len(), 2);
	assert_eq!(shape(&docs[1]), "+MAP,=VAL b,=VAL 2,=VAL c,=ALI 0,-MAP");
	assert_eq!(docs[1].target(0), Some(2));
}

#[test]
fn n03_a_redefined_anchor_leaves_the_old_id_on_the_old_node() {
	let docs = documents("a: &x 1\nb: &x 2\n", Limits::default());
	assert_eq!(shape(&docs[0]), "+MAP,=VAL a,=VAL 1,=VAL b,=VAL 2,-MAP");
	assert_eq!(docs[0].target(0), Some(2));
	assert_eq!(docs[0].target(1), Some(4));
}

#[test]
fn n04_an_alias_after_a_redefinition_names_the_second_definition() {
	let docs = documents("a: &x 1\nb: *x\nc: &x 2\nd: *x\n", Limits::default());
	assert_eq!(
		shape(&docs[0]),
		"+MAP,=VAL a,=VAL 1,=VAL b,=ALI 0,=VAL c,=VAL 2,=VAL d,=ALI 1,-MAP"
	);
	assert_eq!(docs[0].target(0), Some(2));
	assert_eq!(docs[0].target(1), Some(6));
}

#[test]
fn n05_the_anchor_of_a_key_names_that_key() {
	let docs = documents("? &k a\n: 1\nb: *k\n", Limits::default());
	assert_eq!(shape(&docs[0]), "+MAP,=VAL a,=VAL 1,=VAL b,=ALI 0,-MAP");
	assert_eq!(docs[0].target(0), Some(1));
}

#[test]
fn n06_an_anchor_on_a_mapping_names_the_mapping_for_its_alias() {
	let docs = documents("a: &x {k: v}\nb: *x\n", Limits::default());
	assert_eq!(
		shape(&docs[0]),
		"+MAP,=VAL a,+MAP,=VAL k,=VAL v,-MAP,=VAL b,=ALI 0,-MAP"
	);
	assert_eq!(docs[0].target(0), Some(2));
}

#[test]
fn n07_the_second_of_two_names_gets_id_one() {
	let docs = documents("a: &x 1\nb: &y 2\nc: *y\n", Limits::default());
	assert_eq!(
		shape(&docs[0]),
		"+MAP,=VAL a,=VAL 1,=VAL b,=VAL 2,=VAL c,=ALI 1,-MAP"
	);
	assert_eq!(docs[0].target(1), Some(4));
}

#[test]
fn n08_an_anchor_with_a_non_ascii_name_is_refused_as_the_library_refuses_it() {
	let input = "a: &é 1\nb: *é\n";
	let docs = documents(input, Limits::default());
	let old = yaml_serde::from_str::<yaml_serde::Value>(input).expect_err("refused");
	assert_eq!(
		docs[0].error().map(|error| error.to_string()),
		Some(old.to_string())
	);
}

#[test]
fn n09_an_alias_written_before_its_anchor_is_unknown() {
	let docs = documents("a: *x\nb: &x 1\n", Limits::default());
	assert_eq!(shape(&docs[0]), "+MAP,=VAL a");
	assert_eq!(
		error_of(&docs[0]),
		("unknown anchor at line 1 column 4".to_string(), 1, 4)
	);
	assert_eq!(docs[0].error().map(Error::kind), Some(Kind::Value));
}

#[test]
fn n10_a_failed_document_holds_no_node_at_all() {
	let docs = documents("*a\n", Limits::default());
	assert_eq!(docs.len(), 1);
	assert!(docs[0].is_empty());
	assert!(docs[0].error().is_some());
}

#[test]
fn n11_the_empty_stream_is_a_void_node_at_the_origin() {
	let docs = documents("", Limits::default());
	let (node, mark) = docs[0].event(0).expect("a node");
	assert!(matches!(node, Node::Void));
	assert_eq!((mark.index, mark.line, mark.column), (0, 0, 0));
}

#[test]
fn n13_a_marker_that_opens_an_empty_document_is_a_second_document() {
	let docs = documents("a: 1\n---\n", Limits::default());
	assert_eq!(docs.len(), 2);
	assert_eq!(shape(&docs[0]), "+MAP,=VAL a,=VAL 1,-MAP");
	assert!(docs[1].error().is_none());
}

#[test]
fn n14_anchors_on_root_scalars_of_two_documents_are_both_zero() {
	let docs = documents("---\n&x 1\n---\n&y 2\n", Limits::default());
	assert_eq!(docs.len(), 2);
	assert!(docs.iter().all(|doc| doc.error().is_none()));
	assert_eq!(docs[0].target(0), Some(0));
	assert_eq!(docs[1].target(0), Some(0));
}

#[test]
fn n15_an_anchored_flow_mapping_is_named_at_its_start() {
	let docs = documents("&x {a: 1}\n", Limits::default());
	assert_eq!(shape(&docs[0]), "+MAP,=VAL a,=VAL 1,-MAP");
	assert_eq!(docs[0].target(0), Some(0));
}

#[test]
fn n16_an_anchor_with_no_content_is_an_empty_scalar_it_names() {
	let docs = documents("&x\n", Limits::default());
	assert_eq!(shape(&docs[0]), "=VAL ");
	assert_eq!(docs[0].target(0), Some(0));
}

#[test]
fn n17_a_scalar_keeps_its_style_and_its_resolved_text() {
	let docs = documents("- 'p'\n- \"a\\nb\"\n", Limits::default());
	let styles: Vec<(crate::scanner::ScalarStyle, String)> = (1..=2)
		.filter_map(|at| match docs[0].event(at) {
			Some((Node::Scalar { value, style, .. }, _)) => Some((*style, value.to_string())),
			_ => None,
		})
		.collect();
	assert_eq!(
		styles,
		vec![
			(crate::scanner::ScalarStyle::SingleQuoted, "p".to_string()),
			(
				crate::scanner::ScalarStyle::DoubleQuoted,
				"a\nb".to_string()
			),
		]
	);
}

#[test]
fn n18_each_node_carries_the_mark_where_it_starts() {
	let docs = documents("a: 1\nb: 2\n", Limits::default());
	let at = |index: usize| {
		let (_, mark) = docs[0].event(index).expect("a node");
		(mark.line, mark.column)
	};
	assert_eq!(at(0), (0, 0));
	assert_eq!(at(3), (1, 0));
	assert_eq!(at(4), (1, 3));
}

#[test]
fn n19_an_alias_node_carries_the_mark_of_its_token() {
	let docs = documents("a: &x 1\nb: *x\n", Limits::default());
	let (node, mark) = docs[0].event(4).expect("a node");
	assert!(matches!(node, Node::Alias(0)));
	assert_eq!((mark.index, mark.line, mark.column), (11, 1, 3));
}

#[test]
fn n20_the_marks_of_a_second_document_restart_at_its_first_line() {
	let docs = documents("a: 1\n---\nb: 2\n", Limits::default());
	let (_, mark) = docs[1].event(0).expect("a node");
	assert_eq!((mark.line, mark.column), (2, 0));
}

#[test]
fn n21_a_tag_past_the_ceiling_on_a_sequence_is_refused_at_its_start() {
	let input = "%TAG !a! !p\n---\n!a!x [1]\n";
	let docs = documents(input, with_expanded_bytes(2));
	assert_eq!(
		error_of(&docs[0]),
		(
			"tag expansion limit exceeded at line 3 column 1".to_string(),
			3,
			1
		)
	);
	assert_eq!(docs[0].error().map(Error::kind), Some(Kind::Limit));
	assert!(docs[0].is_empty());
}

#[test]
fn n22_a_tag_past_the_ceiling_on_a_mapping_is_refused_at_its_start() {
	let input = "%TAG !a! !p\n---\n!a!x {k: 1}\n";
	let docs = documents(input, with_expanded_bytes(2));
	assert_eq!(
		error_of(&docs[0]),
		(
			"tag expansion limit exceeded at line 3 column 1".to_string(),
			3,
			1
		)
	);
}

#[test]
fn n23_the_tag_budget_of_one_document_is_not_the_budget_of_the_next() {
	let input = "%TAG !a! !p\n---\n- !a!x 1\n- !a!y 2\n---\n- !abcdefgh 3\n";
	let docs = documents(input, with_expanded_bytes(6));
	assert_eq!(docs.len(), 2);
	assert!(docs.iter().all(|doc| doc.error().is_none()));
	assert_eq!(shape(&docs[0]), "+SEQ,=VAL !px 1,=VAL !py 2,-SEQ");
	assert_eq!(shape(&docs[1]), "+SEQ,=VAL !abcdefgh 3,-SEQ");
}

#[test]
fn n24_a_scalar_keeps_its_anchor_and_its_tag() {
	let docs = documents("%TAG !a! !p\n---\n- &x !a!v 1\n", Limits::default());
	assert_eq!(shape(&docs[0]), "+SEQ,=VAL !pv 1,-SEQ");
	assert_eq!(docs[0].target(0), Some(1));
}
