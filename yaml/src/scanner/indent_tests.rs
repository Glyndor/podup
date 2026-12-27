//! Tests of the block structure of the scanner, on scanners prepared by
//! `primed`. Follows libyaml's `scanner.c`; see `yaml/LICENSE-libyaml`.

use super::*;
use crate::scanner::primed;
use crate::scanner::simple_key::SimpleKey;
use crate::scanner::ScalarStyle;

const S0: &str = "StreamStart 0:0:0-0:0:0";

fn at(line: usize, column: usize, index: usize) -> Mark {
	Mark {
		index,
		line,
		column,
	}
}

fn key(scanner: &Scanner<'_>) -> SimpleKey {
	scanner
		.simple_keys
		.first()
		.copied()
		.expect("the stream opens one key")
}

fn refusal(result: Result<(), Error>) -> (String, usize) {
	let error = result.expect_err("refused");
	let index = error.location().expect("a position").index();
	(error.to_string(), index)
}

/// Validate and consume one character, as the caller does before a fetch.
fn consume(scanner: &mut Scanner<'_>) {
	scanner.require(1).expect("the character is validated");
	scanner.skip();
}

/// Queue the scalar `a` that a plain key would be read as.
fn push_scalar(scanner: &mut Scanner<'_>) {
	scanner.tokens.push_back(Token::new(
		TokenKind::Scalar {
			value: "a".into(),
			style: ScalarStyle::Plain,
		},
		at(0, 0, 0),
		at(0, 1, 1),
	));
}

#[test]
fn a_dash_at_the_top_opens_a_block_sequence() {
	let mut s = primed("- a", 0);
	s.fetch_block_entry().expect("a sequence may begin here");
	assert_eq!(
		s.queue_dump(),
		format!("{S0} ; BlockSequenceStart 0:0:0-0:0:0 ; BlockEntry 0:0:0-0:1:1")
	);
	assert_eq!(s.indent, Some(0));
	assert_eq!(s.indents, vec![None]);
	assert!(s.simple_key_allowed);
}

#[test]
fn a_dash_after_a_dash_opens_a_nested_sequence_at_its_column() {
	let mut s = primed("- - x", 0);
	s.fetch_block_entry().expect("a sequence may begin here");
	consume(&mut s);
	s.require(4).expect("four characters are validated");
	s.fetch_block_entry()
		.expect("a nested sequence may begin here");
	assert_eq!(
		s.queue_dump(),
		format!(
			"{S0} ; BlockSequenceStart 0:0:0-0:0:0 ; BlockEntry 0:0:0-0:1:1 ; \
			 BlockSequenceStart 0:2:2-0:2:2 ; BlockEntry 0:2:2-0:3:3"
		)
	);
	assert_eq!(s.indent, Some(2));
}

#[test]
fn a_dash_on_the_next_line_at_the_same_column_adds_no_sequence() {
	let mut s = primed("-\n-", 0);
	s.fetch_block_entry().expect("a sequence may begin here");
	consume(&mut s);
	s.require(4).expect("four characters are validated");
	s.fetch_block_entry().expect("an entry follows the first");
	assert_eq!(
		s.queue_dump(),
		format!(
			"{S0} ; BlockSequenceStart 0:0:0-0:0:0 ; BlockEntry 0:0:0-0:1:1 ; \
			 BlockEntry 1:0:2-1:1:3"
		)
	);
}

#[test]
fn a_dash_in_flow_context_opens_no_sequence() {
	let mut s = primed("- ", 0);
	s.flow_level = 1;
	s.fetch_block_entry().expect("an entry is read in flow");
	assert_eq!(s.queue_dump(), format!("{S0} ; BlockEntry 0:0:0-0:1:1"));
	assert_eq!(s.indent, None);
}

#[test]
fn a_dash_where_no_entry_is_allowed_is_an_error() {
	let mut s = primed("- ", 0);
	s.simple_key_allowed = false;
	assert_eq!(
		refusal(s.fetch_block_entry()),
		(
			"block sequence entries are not allowed in this context".to_string(),
			0
		)
	);
}

#[test]
fn a_dash_error_names_the_position_of_the_dash() {
	let mut s = primed(" - ", 1);
	s.simple_key_allowed = false;
	assert_eq!(
		refusal(s.fetch_block_entry()),
		(
			"block sequence entries are not allowed in this context at line 1 column 2".to_string(),
			1
		)
	);
}

#[test]
fn a_question_mark_at_the_top_opens_a_block_mapping() {
	let mut s = primed("? a", 0);
	s.fetch_key().expect("a key may begin here");
	assert_eq!(
		s.queue_dump(),
		format!("{S0} ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:1:1")
	);
	assert!(s.simple_key_allowed);
}

#[test]
fn a_question_mark_in_flow_context_opens_no_mapping() {
	let mut s = primed("? a", 0);
	s.flow_level = 1;
	s.fetch_key().expect("a key is read in flow");
	assert_eq!(s.queue_dump(), format!("{S0} ; Key 0:0:0-0:1:1"));
	assert!(!s.simple_key_allowed);
}

#[test]
fn a_question_mark_where_no_key_is_allowed_is_an_error() {
	let mut s = primed("? a", 0);
	s.simple_key_allowed = false;
	assert_eq!(
		refusal(s.fetch_key()),
		(
			"mapping keys are not allowed in this context".to_string(),
			0
		)
	);
}

#[test]
fn a_colon_at_the_top_opens_a_block_mapping() {
	let mut s = primed(": x", 0);
	s.fetch_value().expect("a value may begin here");
	assert_eq!(
		s.queue_dump(),
		format!("{S0} ; BlockMappingStart 0:0:0-0:0:0 ; Value 0:0:0-0:1:1")
	);
	assert!(s.simple_key_allowed);
}

#[test]
fn a_colon_in_flow_context_opens_no_mapping() {
	let mut s = primed(": x", 0);
	s.flow_level = 1;
	s.fetch_value().expect("a value is read in flow");
	assert_eq!(s.queue_dump(), format!("{S0} ; Value 0:0:0-0:1:1"));
	assert!(!s.simple_key_allowed);
}

#[test]
fn a_colon_where_no_value_is_allowed_is_an_error() {
	let mut s = primed(": x", 0);
	s.simple_key_allowed = false;
	assert_eq!(
		refusal(s.fetch_value()),
		(
			"mapping values are not allowed in this context".to_string(),
			0
		)
	);
}

#[test]
fn a_colon_after_a_simple_key_inserts_the_key_before_it() {
	let mut s = primed("a: b", 0);
	s.save_simple_key().expect("a key may begin here");
	push_scalar(&mut s);
	consume(&mut s);
	s.require(4).expect("four characters are validated");
	s.fetch_value().expect("the key is confirmed by its colon");
	assert_eq!(
		s.queue_dump(),
		format!(
			"{S0} ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:0:0 ; \
			 Scalar(Plain,\"a\") 0:0:0-0:1:1 ; Value 0:1:1-0:2:2"
		)
	);
	assert!(!key(&s).possible);
	assert!(!s.simple_key_allowed);
}

#[test]
fn a_simple_key_at_the_indent_adds_no_mapping_start() {
	let mut s = primed("a: b", 0);
	s.indent = Some(0);
	s.indents = vec![None];
	s.save_simple_key().expect("a key may begin here");
	push_scalar(&mut s);
	consume(&mut s);
	s.require(4).expect("four characters are validated");
	s.fetch_value().expect("the key is confirmed by its colon");
	assert_eq!(
		s.queue_dump(),
		format!(
			"{S0} ; Key 0:0:0-0:0:0 ; Scalar(Plain,\"a\") 0:0:0-0:1:1 ; \
			 Value 0:1:1-0:2:2"
		)
	);
}

#[test]
fn a_simple_key_after_the_head_is_inserted_at_its_offset_in_the_queue() {
	let mut s = primed("a: b", 0);
	s.save_simple_key().expect("a key may begin here");
	push_scalar(&mut s);
	s.tokens.pop_front();
	s.tokens_parsed = 1;
	consume(&mut s);
	s.require(4).expect("four characters are validated");
	s.fetch_value().expect("the key is confirmed by its colon");
	assert_eq!(
		s.queue_dump(),
		"BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:0:0 ; \
		 Scalar(Plain,\"a\") 0:0:0-0:1:1 ; Value 0:1:1-0:2:2"
	);
}

#[test]
fn a_simple_key_in_flow_context_adds_no_mapping_start() {
	let mut s = primed("a: b", 0);
	s.flow_level = 1;
	s.save_simple_key().expect("a key may begin here");
	push_scalar(&mut s);
	consume(&mut s);
	s.require(4).expect("four characters are validated");
	s.fetch_value().expect("the key is confirmed by its colon");
	assert_eq!(
		s.queue_dump(),
		format!(
			"{S0} ; Key 0:0:0-0:0:0 ; Scalar(Plain,\"a\") 0:0:0-0:1:1 ; \
			 Value 0:1:1-0:2:2"
		)
	);
}

#[test]
fn a_question_mark_then_a_dedent_closes_the_mapping() {
	let mut s = primed("? a", 0);
	s.fetch_key().expect("a key may begin here");
	consume(&mut s);
	s.unroll_indent(None);
	assert_eq!(
		s.queue_dump(),
		format!(
			"{S0} ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:1:1 ; \
			 BlockEnd 0:2:2-0:2:2"
		)
	);
	assert_eq!(s.indent, None);
}

#[test]
fn a_dedent_closes_each_level_deeper_than_the_column() {
	let mut s = primed("x", 0);
	s.indent = Some(4);
	s.indents = vec![None, Some(0), Some(2)];
	s.unroll_indent(Some(0));
	assert_eq!(
		s.queue_dump(),
		format!("{S0} ; BlockEnd 0:0:0-0:0:0 ; BlockEnd 0:0:0-0:0:0")
	);
	assert_eq!(s.indent, Some(0));
	assert_eq!(s.indents, vec![None]);
}

#[test]
fn a_dedent_in_flow_context_closes_nothing() {
	let mut s = primed("x", 0);
	s.indent = Some(4);
	s.indents = vec![None, Some(0), Some(2)];
	s.flow_level = 1;
	s.unroll_indent(Some(0));
	assert_eq!(s.queue_dump(), S0);
	assert_eq!(s.indent, Some(4));
}

#[test]
fn a_dedent_at_no_indent_closes_nothing() {
	let mut s = primed("x", 0);
	s.unroll_indent(Some(0));
	assert_eq!(s.queue_dump(), S0);
	assert_eq!(s.indent, None);
}

#[test]
fn a_column_at_the_current_indent_opens_nothing() {
	let mut s = primed("x", 0);
	s.indent = Some(0);
	s.roll_indent(0, None, TokenKind::BlockMappingStart, at(0, 0, 0));
	assert_eq!(s.queue_dump(), S0);
	assert!(s.indents.is_empty());
}
