//! The one-line form of each kind of event. Every row is checked against the
//! span it is given, so the span is part of each expected line.

use super::*;
use crate::error::Mark;

fn at(line: usize, column: usize, index: usize) -> Mark {
	Mark {
		index,
		line,
		column,
	}
}

/// The event of `kind`, spanning from 0:0:0 to 1:2:3, as one line.
fn line(kind: EventKind) -> String {
	Event::new(kind, at(0, 0, 0), at(1, 2, 3)).describe()
}

#[test]
fn v01_stream_start() {
	assert_eq!(line(EventKind::StreamStart), "+STR 0:0:0-1:2:3");
	assert_eq!(line(EventKind::StreamEnd), "-STR 0:0:0-1:2:3");
}

#[test]
fn v02_document_start_with_version_and_tag() {
	let kind = EventKind::DocumentStart {
		version: Some((1, 2)),
		tags: vec![TagDirective {
			handle: "!e!".to_owned(),
			prefix: b"x:".to_vec(),
		}],
		implicit: false,
	};
	assert_eq!(line(kind), "+DOC --- %YAML 1.2 %TAG !e! x: 0:0:0-1:2:3");
}

#[test]
fn v03_document_start_implicit_and_empty() {
	let kind = EventKind::DocumentStart {
		version: None,
		tags: Vec::new(),
		implicit: true,
	};
	assert_eq!(line(kind), "+DOC 0:0:0-1:2:3");
}

#[test]
fn v04_document_end_explicit_and_implicit() {
	assert_eq!(
		line(EventKind::DocumentEnd { implicit: false }),
		"-DOC ... 0:0:0-1:2:3"
	);
	assert_eq!(
		line(EventKind::DocumentEnd { implicit: true }),
		"-DOC 0:0:0-1:2:3"
	);
}

#[test]
fn v05_alias() {
	let kind = EventKind::Alias {
		anchor: "a".to_owned(),
	};
	assert_eq!(line(kind), "=ALI *a 0:0:0-1:2:3");
}

#[test]
fn v06_scalar_with_anchor_tag_and_escaped_value() {
	let kind = EventKind::Scalar {
		anchor: Some("a".to_owned()),
		tag: Some(Tag::verbatim(b"!t")),
		value: "x\ny".to_owned(),
		style: ScalarStyle::Literal,
		plain_implicit: false,
		quoted_implicit: false,
	};
	assert_eq!(line(kind), "=VAL &a <!t> Literal \"x\\ny\" 0:0:0-1:2:3");
}

#[test]
fn v07_plain_scalar_implicit_when_plain() {
	let kind = EventKind::Scalar {
		anchor: None,
		tag: None,
		value: "v".to_owned(),
		style: ScalarStyle::Plain,
		plain_implicit: true,
		quoted_implicit: false,
	};
	assert_eq!(line(kind), "=VAL Plain \"v\" p 0:0:0-1:2:3");
}

#[test]
fn v08_quoted_scalar_implicit_when_quoted() {
	let kind = EventKind::Scalar {
		anchor: None,
		tag: None,
		value: "v".to_owned(),
		style: ScalarStyle::DoubleQuoted,
		plain_implicit: false,
		quoted_implicit: true,
	};
	assert_eq!(line(kind), "=VAL DoubleQuoted \"v\" q 0:0:0-1:2:3");
}

#[test]
fn v09_flow_sequence_without_properties() {
	let kind = EventKind::SequenceStart {
		anchor: None,
		tag: None,
		implicit: true,
		style: CollectionStyle::Flow,
	};
	assert_eq!(line(kind), "+SEQ [] 0:0:0-1:2:3");
}

#[test]
fn v10_block_mapping_with_anchor_and_explicit_tag() {
	let kind = EventKind::MappingStart {
		anchor: Some("m".to_owned()),
		tag: Some(Tag::verbatim(b"!")),
		implicit: false,
		style: CollectionStyle::Block,
	};
	assert_eq!(line(kind), "+MAP &m <!> explicit 0:0:0-1:2:3");
}

#[test]
fn v11_collection_ends() {
	assert_eq!(line(EventKind::SequenceEnd), "-SEQ 0:0:0-1:2:3");
	assert_eq!(line(EventKind::MappingEnd), "-MAP 0:0:0-1:2:3");
}

#[test]
fn v12_a_tag_that_is_not_utf8_is_shown_with_the_replacement_character() {
	let kind = EventKind::Scalar {
		anchor: None,
		tag: Some(Tag::verbatim(b"!t\xff")),
		value: "v".to_owned(),
		style: ScalarStyle::Plain,
		plain_implicit: false,
		quoted_implicit: false,
	};
	assert_eq!(line(kind), "=VAL <!t\u{FFFD}> Plain \"v\" 0:0:0-1:2:3");
}

#[test]
fn v13_a_prefix_that_is_not_utf8_is_shown_with_the_replacement_character() {
	let kind = EventKind::DocumentStart {
		version: None,
		tags: vec![TagDirective {
			handle: "!e!".to_owned(),
			prefix: b"x\xff:".to_vec(),
		}],
		implicit: false,
	};
	assert_eq!(line(kind), "+DOC --- %TAG !e! x\u{FFFD}: 0:0:0-1:2:3");
}

#[test]
fn v14_both_implicit_flags_are_shown() {
	let kind = EventKind::Scalar {
		anchor: None,
		tag: None,
		value: "v".to_owned(),
		style: ScalarStyle::Plain,
		plain_implicit: true,
		quoted_implicit: true,
	};
	assert_eq!(line(kind), "=VAL Plain \"v\" p q 0:0:0-1:2:3");
}
