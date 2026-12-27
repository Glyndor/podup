//! Tests of the simple-key bookkeeping, on scanners prepared by `primed`.
//! Follows libyaml's `scanner.c`; see `yaml/LICENSE-libyaml`.

use super::*;
use crate::scanner::primed;

const EXPECTED: &str = "could not find expected ':', while scanning a simple key";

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

fn skip_n(scanner: &mut Scanner<'_>, count: usize) {
	for _ in 0..count {
		scanner.require(1).expect("the character is validated");
		scanner.skip();
	}
}

fn refusal(result: Result<(), Error>) -> (String, usize) {
	let error = result.expect_err("refused");
	let index = error.location().expect("a position").index();
	(error.to_string(), index)
}

#[test]
fn save_records_the_key_at_the_first_token() {
	let mut s = primed("ab: c", 0);
	s.save_simple_key().expect("saved");
	assert_eq!(
		key(&s),
		SimpleKey {
			possible: true,
			required: false,
			token_number: 1,
			mark: at(0, 0, 0),
		}
	);
	assert_eq!(s.not_simple_keys, 0);
}

#[test]
fn a_key_at_the_block_indent_is_required() {
	let mut s = primed("ab", 0);
	s.indent = Some(0);
	s.save_simple_key().expect("saved");
	assert!(key(&s).required);
}

#[test]
fn a_key_inside_a_flow_collection_is_not_required() {
	let mut s = primed("ab", 0);
	s.indent = Some(0);
	s.flow_level = 1;
	s.save_simple_key().expect("saved");
	assert!(!key(&s).required);
}

#[test]
fn no_key_is_saved_where_one_is_not_allowed() {
	let mut s = primed("ab", 0);
	s.simple_key_allowed = false;
	s.save_simple_key().expect("saved");
	assert_eq!(key(&s), SimpleKey::default());
	assert_eq!(s.not_simple_keys, 1);
}

#[test]
fn saving_again_moves_the_key_to_the_later_character() {
	let mut s = primed("ab", 0);
	s.save_simple_key().expect("saved");
	skip_n(&mut s, 1);
	s.save_simple_key().expect("saved");
	assert_eq!(
		key(&s),
		SimpleKey {
			possible: true,
			required: false,
			token_number: 1,
			mark: at(0, 1, 1),
		}
	);
}

#[test]
fn saving_over_a_required_key_is_an_error() {
	let mut s = primed("ab", 0);
	s.indent = Some(0);
	s.save_simple_key().expect("saved");
	assert_eq!(refusal(s.save_simple_key()), (EXPECTED.to_owned(), 0));
}

#[test]
fn removing_a_key_makes_it_impossible() {
	let mut s = primed("ab", 0);
	s.remove_simple_key().expect("removed");
	assert!(!key(&s).possible);
}

#[test]
fn removing_a_saved_key_makes_it_impossible() {
	let mut s = primed("ab", 0);
	s.save_simple_key().expect("saved");
	s.remove_simple_key().expect("removed");
	assert!(!key(&s).possible);
}

#[test]
fn removing_a_required_key_is_an_error() {
	let mut s = primed("ab", 0);
	s.indent = Some(0);
	s.save_simple_key().expect("saved");
	assert_eq!(refusal(s.remove_simple_key()), (EXPECTED.to_owned(), 0));
}

#[test]
fn a_key_of_1024_bytes_on_its_line_is_still_alive() {
	let input = "a".repeat(2000);
	let mut s = primed(&input, 0);
	s.save_simple_key().expect("saved");
	skip_n(&mut s, 1024);
	s.stale_simple_keys().expect("no error");
	assert!(key(&s).possible);
	assert_eq!(s.not_simple_keys, 0);
}

#[test]
fn a_key_of_1025_bytes_on_its_line_is_stale() {
	let input = "a".repeat(2000);
	let mut s = primed(&input, 0);
	s.save_simple_key().expect("saved");
	skip_n(&mut s, 1025);
	s.stale_simple_keys().expect("no error");
	assert!(!key(&s).possible);
	assert_eq!(s.not_simple_keys, 1);
}

#[test]
fn a_required_key_that_goes_stale_is_an_error_at_the_key_width() {
	let input = "a".repeat(2000);
	let mut s = primed(&input, 0);
	s.indent = Some(0);
	s.save_simple_key().expect("saved");
	skip_n(&mut s, 1025);
	assert_eq!(
		refusal(s.stale_simple_keys()),
		(
			"could not find expected ':' at line 1 column 1026, while scanning a simple key"
				.to_owned(),
			1025
		)
	);
}

#[test]
fn a_key_that_leaves_its_line_is_stale() {
	let input = "a\nb";
	let mut s = primed(input, 0);
	s.save_simple_key().expect("saved");
	skip_n(&mut s, 2);
	s.stale_simple_keys().expect("no error");
	assert!(!key(&s).possible);
}

#[test]
fn a_required_key_that_leaves_its_line_is_an_error() {
	let input = "a\nb";
	let mut s = primed(input, 0);
	s.indent = Some(0);
	s.save_simple_key().expect("saved");
	skip_n(&mut s, 2);
	assert_eq!(
		refusal(s.stale_simple_keys()),
		(
			"could not find expected ':' at line 2 column 1, while scanning a simple key"
				.to_owned(),
			2
		)
	);
}

#[test]
fn the_byte_ceiling_counts_bytes_not_characters_at_1024() {
	let input = "\u{e9}".repeat(600);
	let mut s = primed(&input, 0);
	s.save_simple_key().expect("saved");
	skip_n(&mut s, 512);
	s.stale_simple_keys().expect("no error");
	assert!(key(&s).possible);
}

#[test]
fn the_byte_ceiling_counts_bytes_not_characters_past_1024() {
	let input = "\u{e9}".repeat(600);
	let mut s = primed(&input, 0);
	s.save_simple_key().expect("saved");
	skip_n(&mut s, 513);
	s.stale_simple_keys().expect("no error");
	assert!(!key(&s).possible);
}

#[test]
fn a_flow_key_is_pushed_and_popped() {
	let mut s = primed("ab", 0);
	s.save_simple_key().expect("saved");
	s.push_flow_key();
	assert_eq!(s.simple_keys.len(), 2);
	s.pop_flow_key();
	assert_eq!(s.simple_keys.len(), 1);
	assert_eq!(s.not_simple_keys, 0);
}

#[test]
fn popping_keeps_not_simple_keys_within_the_stack() {
	let mut s = primed("ab", 0);
	s.push_flow_key();
	s.not_simple_keys = 2;
	s.pop_flow_key();
	assert_eq!(s.simple_keys.len(), 1);
	assert_eq!(s.not_simple_keys, 1);
}

#[test]
fn a_key_blocks_the_head_only_for_its_own_token() {
	let mut s = primed("ab", 0);
	s.save_simple_key().expect("saved");
	s.tokens_parsed = 0;
	assert!(!s.key_blocks_head());
	s.tokens_parsed = 1;
	assert!(s.key_blocks_head());
}

#[test]
fn the_stale_walk_passes_over_impossible_keys_to_the_end() {
	let input = "a\nb";
	let mut s = primed(input, 0);
	s.save_simple_key().expect("saved");
	s.push_flow_key();
	s.save_simple_key().expect("saved");
	skip_n(&mut s, 2);
	s.simple_keys.first_mut().expect("the first key").possible = false;
	s.not_simple_keys = 0;
	s.stale_simple_keys().expect("no error");
	assert!(s.simple_keys.iter().all(|k| !k.possible));
	assert_eq!(s.not_simple_keys, 2);
}
