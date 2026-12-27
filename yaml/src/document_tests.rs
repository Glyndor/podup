use super::*;
use crate::error::MORE_THAN_ONE_DOCUMENT;
use crate::legacy::Legacy;

/// Read every document of a loader, until it has none left.
fn collect(mut loader: Loader<'_>) -> Vec<Document> {
	let mut documents = Vec::new();
	while let Some(document) = loader.next_document() {
		documents.push(document);
	}
	documents
}

pub(super) fn documents(input: &str, limits: Limits) -> Vec<Document> {
	collect(Loader::new(input, limits))
}

pub(super) fn with_expanded_bytes(bytes: usize) -> Limits {
	Limits {
		expanded_bytes: Some(bytes),
		..Limits::default()
	}
}

/// The name of a node, followed by the bytes of its tag when it has one.
fn named(name: &str, tag: &Option<Box<Tag>>) -> String {
	match tag {
		Some(tag) => format!("{name} {}", String::from_utf8_lossy(&tag.to_bytes())),
		None => name.to_string(),
	}
}

/// One line per node: `+MAP`, `-MAP`, `+SEQ`, `-SEQ`, `=VAL text`, `=ALI id`,
/// `=VOID`, with the tag after the name when the node is tagged.
fn line(node: &Node) -> String {
	match node {
		Node::Alias(id) => format!("=ALI {id}"),
		Node::Scalar { tag, value, .. } => format!("{} {value}", named("=VAL", tag)),
		Node::SequenceStart { tag } => named("+SEQ", tag),
		Node::SequenceEnd => "-SEQ".to_string(),
		Node::MappingStart { tag } => named("+MAP", tag),
		Node::MappingEnd => "-MAP".to_string(),
		Node::Void => "=VOID".to_string(),
	}
}

/// The lines of every node of the document, joined by commas.
pub(super) fn shape(document: &Document) -> String {
	(0..document.len())
		.filter_map(|at| document.event(at))
		.map(|(node, _)| line(node))
		.collect::<Vec<_>>()
		.join(",")
}

/// The message, the line and the column of the document's error.
pub(super) fn error_of(document: &Document) -> (String, usize, usize) {
	let error = document.error().expect("an error");
	let location = error.location().expect("a location");
	(error.to_string(), location.line(), location.column())
}

#[test]
fn l01_an_empty_stream_is_one_void_node() {
	for input in ["", "# c\n"] {
		let docs = documents(input, Limits::default());
		assert_eq!(docs.len(), 1, "{input:?}");
		assert_eq!(shape(&docs[0]), "=VOID", "{input:?}");
		assert!(docs[0].error().is_none(), "{input:?}");
	}
}

#[test]
fn l02_an_explicit_empty_document_is_one_empty_scalar() {
	let docs = documents("--- \n", Limits::default());
	assert_eq!(docs.len(), 1);
	assert_eq!(shape(&docs[0]), "=VAL ");
}

#[test]
fn l03_each_document_end_gives_one_document_and_the_library_in_use_refuses_two() {
	let input = "a: 1\n---\nb: 2\n";
	let docs = documents(input, Limits::default());
	assert_eq!(docs.len(), 2);
	assert_eq!(shape(&docs[0]), "+MAP,=VAL a,=VAL 1,-MAP");
	assert_eq!(shape(&docs[1]), "+MAP,=VAL b,=VAL 2,-MAP");
	let old = yaml_serde::from_str::<yaml_serde::Value>(input).expect_err("refused");
	assert!(old.to_string().contains(MORE_THAN_ONE_DOCUMENT));
}

#[test]
fn l04_an_alias_names_the_node_of_its_anchor() {
	let docs = documents("a: &x 1\nb: *x\n", Limits::default());
	assert_eq!(docs.len(), 1);
	assert_eq!(shape(&docs[0]), "+MAP,=VAL a,=VAL 1,=VAL b,=ALI 0,-MAP");
	assert_eq!(docs[0].target(0), Some(2));
}

#[test]
fn l05_an_unknown_alias_is_stored_after_the_nodes_before_it() {
	let input = "a: *nope\n";
	let docs = documents(input, Limits::default());
	assert_eq!(docs.len(), 1);
	assert_eq!(shape(&docs[0]), "+MAP,=VAL a");
	assert_eq!(
		error_of(&docs[0]),
		("unknown anchor at line 1 column 4".to_string(), 1, 4)
	);
	let old = yaml_serde::from_str::<yaml_serde::Value>(input).expect_err("refused");
	assert_eq!(error_of(&docs[0]).0, old.to_string());
}

#[test]
fn l06_an_alias_first_in_the_stream_is_refused_at_its_start() {
	let input = "*a\n";
	let docs = documents(input, Limits::default());
	assert_eq!(docs.len(), 1);
	assert_eq!(error_of(&docs[0]), ("unknown anchor".to_string(), 1, 1));
	let old = yaml_serde::from_str::<yaml_serde::Value>(input).expect_err("refused");
	assert_eq!(error_of(&docs[0]).0, old.to_string());
}

#[test]
fn l07_anchors_belong_to_their_document() {
	let docs = documents("&x a\n---\n*x\n", Limits::default());
	assert_eq!(docs.len(), 2);
	assert!(docs[0].error().is_none());
	assert_eq!(
		error_of(&docs[1]),
		("unknown anchor at line 3 column 1".to_string(), 3, 1)
	);
}

#[test]
fn l08_an_alias_inside_its_own_anchored_collection_is_a_node() {
	let docs = documents("a: &x [*x]\n", Limits::default());
	assert_eq!(docs.len(), 1);
	assert!(docs[0].error().is_none());
	assert_eq!(shape(&docs[0]), "+MAP,=VAL a,+SEQ,=ALI 0,-SEQ,-MAP");
	assert_eq!(docs[0].target(0), Some(2));
}

#[test]
fn l09_a_syntax_error_is_kept_after_the_nodes_read_before_it() {
	let input = "a: [1\n";
	let docs = documents(input, Limits::default());
	assert_eq!(docs.len(), 1);
	assert_eq!(shape(&docs[0]), "+MAP,=VAL a,+SEQ,=VAL 1");
	let old = yaml_serde::from_str::<yaml_serde::Value>(input).expect_err("refused");
	assert_eq!(error_of(&docs[0]).0, old.to_string());
}

#[test]
fn l10_each_document_has_its_own_error() {
	let docs = documents("a: 1\n---\n[\n", Limits::default());
	assert_eq!(docs.len(), 2);
	assert!(docs[0].error().is_none());
	assert!(docs[1].error().is_some());
}

#[test]
fn l11_a_failed_document_is_returned_once_and_every_later_call_gives_none() {
	let input = "a: [1\n---\nb: 2\n";
	let mut loader = Loader::new(input, Limits::default());
	let failed = loader.next_document().expect("the failed document");
	assert_eq!(
		error_of(&failed),
		(
			"did not find expected ',' or ']' at line 2 column 1, while parsing a flow sequence at line 1 column 4"
				.to_string(),
			2,
			1
		)
	);
	let old = yaml_serde::from_str::<yaml_serde::Value>(input).expect_err("refused");
	assert_eq!(error_of(&failed).0, old.to_string());
	for _ in 0..4 {
		assert!(loader.next_document().is_none());
	}
}

/// Each document declares its own `%TAG`. Its two tags cost 3 bytes each, 6 in
/// all, under a ceiling of 7: that is each document under the ceiling. Counted per
/// stream the second document would reach 12 and be refused.
#[test]
fn t5_the_tag_byte_budget_is_counted_per_document_not_per_stream() {
	let one = "%TAG !e! x:\n---\n- !e!a 1\n- !e!a 2\n...\n";
	let docs = documents(&format!("{one}{one}"), with_expanded_bytes(7));
	assert_eq!(docs.len(), 2);
	for doc in &docs {
		assert!(doc.error().is_none());
		assert_eq!(shape(doc), "+SEQ,=VAL x:a 1,=VAL x:a 2,-SEQ");
	}
}

#[test]
fn d1a_a_redefined_anchor_takes_its_latest_definition() {
	let docs = documents("a: &x 1\nb: &x 2\nc: &y 3\nd: *x\n", Limits::default());
	assert_eq!(docs.len(), 1);
	assert!(docs[0].error().is_none());
	assert_eq!(
		shape(&docs[0]),
		"+MAP,=VAL a,=VAL 1,=VAL b,=VAL 2,=VAL c,=VAL 3,=VAL d,=ALI 1,-MAP"
	);
	assert_eq!(docs[0].target(1), Some(4));
}

#[test]
fn d1b_the_library_in_use_gives_a_redefined_anchor_the_next_id() {
	let input = "a: &x 1\nb: &x 2\nc: &y 3\nd: *x\n";
	let docs = collect(Loader::with_policy::<Legacy>(input, Limits::default()));
	assert_eq!(docs.len(), 1);
	assert!(docs[0].error().is_none());
	assert_eq!(
		shape(&docs[0]),
		"+MAP,=VAL a,=VAL 1,=VAL b,=VAL 2,=VAL c,=VAL 3,=VAL d,=ALI 1,-MAP"
	);
	assert_eq!(docs[0].target(1), Some(6));
	let old: std::collections::BTreeMap<String, i64> = yaml_serde::from_str(input).expect("loads");
	assert_eq!(old.get("d"), Some(&3));
}

#[test]
fn d1c_five_thousand_definitions_keep_one_id_each() {
	let mut input = String::new();
	for i in 0..5_000 {
		input.push_str(&format!("k{i}: &x {i}\n"));
	}
	input.push_str("z: *x\n");
	let docs = documents(&input, Limits::default());
	assert_eq!(docs.len(), 1);
	let document = &docs[0];
	assert!(document.error().is_none());
	assert_eq!(document.target(4_999), Some(10_000));
	assert_eq!(document.target(5_000), None);
	assert!(matches!(
		document.event(10_002),
		Some((Node::Alias(4_999), _))
	));
}

#[test]
fn t1_tags_within_the_byte_ceiling_load() {
	let docs = documents(
		"%TAG !a! !p\n---\n- !a!x 1\n- !a!y 2\n",
		with_expanded_bytes(6),
	);
	assert_eq!(docs.len(), 1);
	assert!(docs[0].error().is_none());
	assert_eq!(shape(&docs[0]), "+SEQ,=VAL !px 1,=VAL !py 2,-SEQ");
}

#[test]
fn t2_the_tag_that_passes_the_byte_ceiling_is_refused_and_the_nodes_before_it_kept() {
	let docs = documents(
		"%TAG !a! !p\n---\n- !a!x 1\n- !a!y 2\n",
		with_expanded_bytes(5),
	);
	assert_eq!(docs.len(), 1);
	assert_eq!(shape(&docs[0]), "+SEQ,=VAL !px 1");
	assert_eq!(
		error_of(&docs[0]),
		(
			"tag expansion limit exceeded at line 4 column 3".to_string(),
			4,
			3
		)
	);
}

#[test]
fn t3_a_verbatim_tag_is_not_charged_without_a_declared_handle() {
	let docs = documents("- !abcdefgh 1\n", with_expanded_bytes(1));
	assert_eq!(docs.len(), 1);
	assert!(docs[0].error().is_none());
	assert_eq!(shape(&docs[0]), "+SEQ,=VAL !abcdefgh 1,-SEQ");
}

#[test]
fn t4_many_declared_tags_are_refused_under_the_compose_ceiling() {
	let mut input = format!("%TAG !a! !{}\n---\n", "p".repeat(1_000));
	input.push_str(&"- !a!x 1\n".repeat(20_000));
	let docs = documents(&input, Limits::compose());
	assert_eq!(docs.len(), 1);
	assert!(error_of(&docs[0])
		.0
		.starts_with("tag expansion limit exceeded"));
	assert!(yaml_serde::from_str::<yaml_serde::Value>(&input).is_ok());
}

#[test]
fn b1_a_byte_order_mark_that_opens_a_line_is_refused_after_its_nodes() {
	let docs = documents("a: 1\n\u{feff}b: 2\n", Limits::default());
	assert_eq!(docs.len(), 1);
	assert_eq!(shape(&docs[0]), "+MAP,=VAL a,=VAL 1");
	assert_eq!(
		error_of(&docs[0]).0,
		"a byte order mark is only allowed at the start of the file at line 2 column 1"
	);
}

#[test]
fn f1_flow_nesting_past_one_hundred_is_refused_at_the_bracket() {
	let docs = documents(&"[".repeat(101), Limits::compose());
	assert_eq!(docs.len(), 1);
	assert_eq!(
		error_of(&docs[0]),
		(
			"flow nesting limit exceeded at line 1 column 101".to_string(),
			1,
			101
		)
	);
}

#[test]
fn s1_a_megabyte_of_flow_brackets_is_read_on_a_small_stack() {
	let input = "[".repeat(1 << 20);
	let handle = std::thread::Builder::new()
		.stack_size(256 * 1024)
		.spawn(move || {
			let docs = documents(&input, Limits::default());
			let document = docs.first().expect("a document");
			let starts = (0..document.len())
				.filter(|&at| matches!(document.event(at), Some((Node::SequenceStart { .. }, _))))
				.count();
			(starts, error_of(document))
		})
		.expect("a thread");
	let (starts, error) = handle.join().expect("no panic");
	assert_eq!(starts, 1 << 20);
	assert_eq!(
		error,
		(
			"did not find expected node content at line 2 column 1, while parsing a flow node"
				.to_string(),
			2,
			1
		)
	);
}

#[test]
fn s2_a_block_nesting_of_half_a_million_loads_on_a_small_stack() {
	let input = format!("{}a\n", "- ".repeat(500_000));
	let handle = std::thread::Builder::new()
		.stack_size(256 * 1024)
		.spawn(move || {
			let docs = documents(&input, Limits::default());
			(
				docs.len(),
				docs.first().is_some_and(|d| d.error().is_none()),
			)
		})
		.expect("a thread");
	let (count, clean) = handle.join().expect("no panic");
	assert_eq!(count, 1);
	assert!(clean);
}

#[cfg(target_pointer_width = "64")]
#[test]
fn m1_a_node_with_its_mark_takes_at_most_56_bytes() {
	assert!(std::mem::size_of::<(Node, Mark)>() <= 56);
}
