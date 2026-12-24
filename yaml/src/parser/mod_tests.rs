//! The start of the stream, the stop after an error or the end, and the token
//! helpers the states are built from.

use super::*;

#[test]
fn k01_empty_stream_starts_and_expects_a_document() {
	let mut parser = Parser::new("", Limits::default());
	let event = parser
		.next_event()
		.expect("the stream starts")
		.expect("an event");
	assert_eq!(event.describe(), "+STR 0:0:0-0:0:0");
	assert_eq!(parser.state, State::ImplicitDocumentStart);
}

#[test]
fn k02_first_token_that_is_not_a_stream_start_is_refused() {
	let mut parser = Parser::new("a", Limits::default());
	parser
		.scanner
		.next_token()
		.expect("the scanner reads the stream start");
	assert_eq!(
		drain(parser),
		vec!["ERR did not find expected <stream-start> @0".to_owned()]
	);
}

#[test]
fn k03_refusal_names_the_place_of_the_token() {
	let mut parser = Parser::new("\n a", Limits::default());
	parser
		.scanner
		.next_token()
		.expect("the scanner reads the stream start");
	assert_eq!(
		drain(parser),
		vec!["ERR did not find expected <stream-start> at line 2 column 2 @2".to_owned()]
	);
}

#[test]
fn k04_nothing_is_produced_after_a_refusal() {
	let mut parser = Parser::new("\n a", Limits::default());
	parser
		.scanner
		.next_token()
		.expect("the scanner reads the stream start");
	assert!(parser.next_event().is_err());
	assert!(matches!(parser.next_event(), Ok(None)));
}

#[test]
fn k05_scanner_error_passes_through_the_parser() {
	assert_eq!(
		dump("\u{1}", Limits::default()),
		vec!["ERR control characters are not allowed @0".to_owned()]
	);
}

#[test]
fn k06_the_end_state_produces_nothing() {
	let mut parser = Parser::new("a", Limits::default());
	parser.state = State::End;
	assert!(matches!(parser.next_event(), Ok(None)));
}

/// No input reaches an empty stack where an entry is expected: the states and
/// the marks are pushed and popped in pairs. The test calls the stack
/// functions on a parser that has opened nothing.
#[test]
fn k07_an_empty_stack_is_an_internal_error() {
	let mut parser = Parser::new("", Limits::default());
	let state = parser.pop_state().expect_err("no state is open");
	assert_eq!(state.to_string(), EMPTY_STACK);
	let mark = parser.pop_mark().expect_err("no mark is open");
	assert_eq!(mark.to_string(), EMPTY_STACK);
}

#[test]
fn k10_a_collection_error_without_an_open_collection_is_internal() {
	let mut parser = Parser::new("a", Limits::default());
	let error = parser.collection_error("while x", "y", Mark::default());
	assert_eq!(error.to_string(), EMPTY_STACK);
}

/// The place of "no token left": the end of `a`, after the line break the
/// scanner closes the last line with.
#[test]
fn k11_no_token_left_names_the_place_the_scanner_reached() {
	let mut parser = Parser::new("a", Limits::default());
	while let Ok(Some(token)) = parser.scanner.next_token() {
		if matches!(token.kind, TokenKind::StreamEnd) {
			break;
		}
	}
	let error = parser.peek().expect_err("the stream is over");
	assert_eq!(
		error.to_string(),
		"no token left to parse at line 2 column 1"
	);
	assert_eq!(error.location().map(|at| at.index()), Some(1));
}

#[test]
fn k08_empty_scalar_sits_at_its_mark() {
	let mark = Mark {
		index: 3,
		line: 1,
		column: 2,
	};
	assert_eq!(
		empty_scalar(mark).describe(),
		"=VAL Plain \"\" p 1:2:3-1:2:3"
	);
}

#[test]
fn k09_collection_error_names_the_start_it_closes() {
	let mut parser = Parser::new("[a", Limits::default());
	parser
		.scanner
		.next_token()
		.expect("the scanner reads the stream start");
	parser.enter_collection().expect("the flow sequence starts");
	let error = parser.collection_error("while x", "y", Mark::default());
	assert_eq!(error.to_string(), "y, while x");
	assert!(parser.marks.is_empty());
}

/// After the stream end was taken, a take has no token and says where the
/// scanner stopped: the same place as `peek`, as k11 pins for peek.
#[test]
fn k12_take_after_the_stream_end_names_the_place() {
	let mut parser = Parser::new("a", Limits::default());
	while let Ok(Some(token)) = parser.scanner.next_token() {
		if matches!(token.kind, TokenKind::StreamEnd) {
			break;
		}
	}
	let error = parser.take().expect_err("the stream is over");
	assert_eq!(
		error.to_string(),
		"no token left to parse at line 2 column 1"
	);
	assert_eq!(error.location().map(|at| at.index()), Some(1));
}
