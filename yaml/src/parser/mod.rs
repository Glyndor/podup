//! The parser: tokens to events. Follows libyaml's `parser.c`; see
//! `yaml/LICENSE-libyaml`.
//!
//! Each call of `next_event` runs one state. What is still open is kept on two
//! heap stacks, so the depth of a document never grows the call stack.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects, clippy::expect_used))]

mod block;
mod document;
mod event;
mod flow;
mod node;
mod tags;

use crate::error::{Error, Mark};
use crate::limits::Limits;
use crate::scanner::{ScalarStyle, Scanner, Token, TokenKind};
use tags::TagTable;

pub use event::{CollectionStyle, Event, EventKind, TagDirective};
pub use tags::Tag;

/// Stands where libyaml would read past the last token, which no state does.
const NO_TOKEN: &str = "no token left to parse";

/// Stands where a stack is empty and the state machine expects an entry.
const EMPTY_STACK: &str = "internal parser error: a stack of open states or marks is empty";

/// What the parser expects next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum State {
	StreamStart,
	ImplicitDocumentStart,
	DocumentStart,
	DocumentContent,
	DocumentEnd,
	BlockNode,
	BlockSequenceFirstEntry,
	BlockSequenceEntry,
	IndentlessSequenceEntry,
	BlockMappingFirstKey,
	BlockMappingKey,
	BlockMappingValue,
	FlowSequenceFirstEntry,
	FlowSequenceEntry,
	FlowSequenceEntryMappingKey,
	FlowSequenceEntryMappingValue,
	FlowSequenceEntryMappingEnd,
	FlowMappingFirstKey,
	FlowMappingKey,
	FlowMappingValue,
	FlowMappingEmptyValue,
	End,
}

/// A parser over one stream. It pulls tokens from the scanner as it needs them.
///
/// The two stacks grow with the nesting of the document and have no ceiling of
/// their own: a document of M bytes that nests block sequences holds M/2
/// levels, one byte of state and 24 bytes of mark each, 12 times the input.
/// They grow only as events are pulled: after `k` events they hold at most `k`
/// levels plus a constant. The depth ceiling lives in the visitor of slice 6,
/// which reads the events after the parser has built them, so it does not bound
/// these stacks.
#[derive(Clone, Debug)]
pub struct Parser<'a> {
	pub(crate) scanner: Scanner<'a>,
	pub(crate) state: State,
	/// Where to go when the node being read is done, the innermost last.
	pub(crate) states: Vec<State>,
	/// Where each open collection starts, for the errors that name it.
	pub(crate) marks: Vec<Mark>,
	pub(crate) tags: TagTable,
	/// Whether an error was returned: nothing is produced after it.
	pub(crate) failed: bool,
}

impl<'a> Parser<'a> {
	/// A parser at the start of `input`, held to the ceilings of `limits`.
	pub fn new(input: &'a str, limits: Limits) -> Self {
		Self::with_scanner(Scanner::new(input, limits))
	}

	/// A parser over a scanner that has not been read from yet.
	pub fn with_scanner(scanner: Scanner<'a>) -> Self {
		Parser {
			scanner,
			state: State::StreamStart,
			states: Vec::new(),
			marks: Vec::new(),
			tags: TagTable::default(),
			failed: false,
		}
	}
}

impl Parser<'_> {
	/// The next event. `None` after the stream end, or after an error.
	pub fn next_event(&mut self) -> Result<Option<Event>, Error> {
		if self.failed || self.state == State::End {
			return Ok(None);
		}
		match self.step() {
			Ok(event) => Ok(Some(event)),
			Err(error) => {
				self.failed = true;
				Err(error)
			}
		}
	}

	/// Run the state the parser is in, and return the event it produces.
	fn step(&mut self) -> Result<Event, Error> {
		match self.state {
			State::StreamStart => self.stream_start(),
			State::ImplicitDocumentStart => self.document_start(true),
			State::DocumentStart => self.document_start(false),
			State::DocumentContent => self.document_content(),
			State::DocumentEnd => self.document_end(),
			State::BlockNode => self.node(true, false),
			State::BlockSequenceFirstEntry => self.block_sequence_entry(true),
			State::BlockSequenceEntry => self.block_sequence_entry(false),
			State::IndentlessSequenceEntry => self.indentless_sequence_entry(),
			State::BlockMappingFirstKey => self.block_mapping_key(true),
			State::BlockMappingKey => self.block_mapping_key(false),
			State::BlockMappingValue => self.block_mapping_value(),
			State::FlowSequenceFirstEntry => self.flow_sequence_entry(true),
			State::FlowSequenceEntry => self.flow_sequence_entry(false),
			State::FlowSequenceEntryMappingKey => self.single_pair_key(),
			State::FlowSequenceEntryMappingValue => self.single_pair_value(),
			State::FlowSequenceEntryMappingEnd => self.single_pair_end(),
			State::FlowMappingFirstKey => self.flow_mapping_key(true),
			State::FlowMappingKey => self.flow_mapping_key(false),
			State::FlowMappingValue => self.flow_mapping_value(false),
			State::FlowMappingEmptyValue => self.flow_mapping_value(true),
			State::End => Err(no_token(self.scanner.mark())),
		}
	}

	/// The stream start: the first token must be `StreamStart`, and it becomes
	/// the event.
	fn stream_start(&mut self) -> Result<Event, Error> {
		let (start, is_start) = {
			let token = self.peek()?;
			(token.start, matches!(token.kind, TokenKind::StreamStart))
		};
		if !is_start {
			return Err(Error::syntax(
				"did not find expected <stream-start>",
				start,
				None,
			));
		}
		self.state = State::ImplicitDocumentStart;
		self.skip()?;
		Ok(Event::new(EventKind::StreamStart, start, start))
	}

	/// The next token, without taking it. The scanner gives none only after its
	/// stream end or an error, which the parser never asks past.
	fn peek(&mut self) -> Result<&Token, Error> {
		let at = self.scanner.mark();
		match self.scanner.peek_token()? {
			Some(token) => Ok(token),
			None => Err(no_token(at)),
		}
	}

	/// The next token, taken.
	fn take(&mut self) -> Result<Token, Error> {
		self.scanner
			.next_token()?
			.ok_or_else(|| no_token(self.scanner.mark()))
	}

	/// The next token, dropped.
	fn skip(&mut self) -> Result<(), Error> {
		self.take().map(|_| ())
	}

	/// The state to return to, `End` when none is left.
	fn pop_state(&mut self) -> Result<State, Error> {
		self.states.pop().ok_or_else(|| self.empty_stack())
	}

	/// The start of the innermost open collection, the default when none is open.
	fn pop_mark(&mut self) -> Result<Mark, Error> {
		self.marks.pop().ok_or_else(|| self.empty_stack())
	}

	/// The error of a stack that is empty where the state machine expects an
	/// entry. No input reaches it: the states and the marks are pushed and popped
	/// in pairs by the states that open and close a collection. The reference
	/// asserts there; this returns the error instead.
	fn empty_stack(&self) -> Error {
		Error::syntax(EMPTY_STACK, self.scanner.mark(), None)
	}

	/// Remember where the collection whose start token is next begins, and take
	/// that token.
	fn enter_collection(&mut self) -> Result<(), Error> {
		let start = self.peek()?.start;
		self.marks.push(start);
		self.skip()
	}

	/// An error inside the innermost open collection, which is named at its
	/// start. The collection is closed by the error.
	fn collection_error(
		&mut self,
		context: &'static str,
		problem: &'static str,
		at: Mark,
	) -> Error {
		match self.marks.pop() {
			Some(mark) => Error::syntax(problem, at, Some((context, mark))),
			None => self.empty_stack(),
		}
	}
}

/// The error of a parser that has no token left to read, at `at`: the place the
/// scanner had reached.
pub(crate) fn no_token(at: Mark) -> Error {
	Error::syntax(NO_TOKEN, at, None)
}

/// An empty plain scalar at `mark`, which is where its text would be.
pub(crate) fn empty_scalar(mark: Mark) -> Event {
	Event::new(
		EventKind::Scalar {
			anchor: None,
			tag: None,
			value: String::new(),
			style: ScalarStyle::Plain,
			plain_implicit: true,
			quoted_implicit: false,
		},
		mark,
		mark,
	)
}

/// The events of a parser, each described, then the error if one ends them.
#[cfg(test)]
pub(crate) fn drain(mut parser: Parser<'_>) -> Vec<String> {
	let mut out = Vec::new();
	loop {
		match parser.next_event() {
			Ok(Some(event)) => out.push(event.describe()),
			Ok(None) => break,
			Err(error) => {
				let index = error.location().map_or(usize::MAX, |at| at.index());
				out.push(format!("ERR {error} @{index}"));
				break;
			}
		}
	}
	out
}

/// The events of `input` read with `limits`, as `drain` gives them.
#[cfg(test)]
pub(crate) fn dump(input: &str, limits: Limits) -> Vec<String> {
	drain(Parser::new(input, limits))
}

#[cfg(test)]
#[path = "mod_tests.rs"]
mod tests;

#[cfg(test)]
mod nesting_tests;
