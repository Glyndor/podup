//! The scanner: text to tokens. It follows libyaml's `scanner.c`; see `yaml/LICENSE-libyaml`.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects, clippy::expect_used))]

mod directives;
mod flow;
mod indent;
mod scalar;
mod simple_key;
mod tags;
mod token;

use std::collections::VecDeque;

use crate::error::{Error, Mark};
use crate::limits::Limits;
use crate::reader::{is_break, Reader};
use simple_key::SimpleKey;

pub use token::{ScalarStyle, Token, TokenKind};

/// A scanner over one document. It reads the text a few characters at a time
/// and queues the tokens it has found until the parser takes them.
#[derive(Clone, Debug)]
pub struct Scanner<'a> {
	/// The characters, and the position of the next one.
	pub(crate) reader: Reader<'a>,
	/// The ceilings this read is held to.
	pub(crate) limits: Limits,
	/// Tokens found and not yet taken by the parser.
	pub(crate) tokens: VecDeque<Token>,
	/// Tokens taken by the parser so far, so that a simple key can name its token.
	pub(crate) tokens_parsed: usize,
	/// Whether the token at the head of the queue may be taken.
	pub(crate) token_available: bool,
	/// Whether the `StreamStart` token has been queued.
	pub(crate) stream_start_produced: bool,
	/// Whether the `StreamEnd` token has been queued.
	pub(crate) stream_end_produced: bool,
	/// Whether an error was returned: nothing is produced after it.
	pub(crate) failed: bool,
	/// The indentation of the block collection being read, `None` at the top.
	pub(crate) indent: Option<usize>,
	/// The indentations of the enclosing collections, the outermost first.
	pub(crate) indents: Vec<Option<usize>>,
	/// How many flow collections are open.
	pub(crate) flow_level: usize,
	/// One candidate simple key per flow level, and one for the block level.
	pub(crate) simple_keys: Vec<SimpleKey>,
	/// Entries of `simple_keys` below this index cannot be a key any more.
	pub(crate) not_simple_keys: usize,
	/// Whether a simple key may begin at the next token.
	pub(crate) simple_key_allowed: bool,
	/// Alias tokens seen so far.
	pub(crate) aliases: usize,
}

impl<'a> Scanner<'a> {
	/// A scanner at the start of `input`, held to the ceilings of `limits`.
	pub fn new(input: &'a str, limits: Limits) -> Self {
		Self::with_reader(Reader::new(input), limits)
	}

	/// A scanner that reads through `reader`, which may use another policy.
	pub fn with_reader(reader: Reader<'a>, limits: Limits) -> Self {
		Scanner {
			reader,
			limits,
			tokens: VecDeque::new(),
			tokens_parsed: 0,
			token_available: false,
			stream_start_produced: false,
			stream_end_produced: false,
			failed: false,
			indent: None,
			indents: Vec::new(),
			flow_level: 0,
			simple_keys: Vec::new(),
			not_simple_keys: 0,
			simple_key_allowed: false,
			aliases: 0,
		}
	}
}

impl Scanner<'_> {
	/// Queue `StreamStart`, and the block-level simple key that the stream opens
	/// with. A key may begin at the first token.
	pub(crate) fn start_stream(&mut self) {
		self.indent = None;
		self.simple_keys.push(SimpleKey::default());
		self.not_simple_keys = 1;
		self.simple_key_allowed = true;
		self.stream_start_produced = true;
		self.tokens
			.push_back(Token::at(TokenKind::StreamStart, self.mark()));
	}

	/// Validate `count` characters ahead, or as many as the input has.
	#[inline]
	pub(crate) fn require(&mut self, count: usize) -> Result<(), Error> {
		self.reader.require(count)
	}

	/// The position of the next character.
	#[inline]
	pub(crate) fn mark(&self) -> Mark {
		self.reader.mark()
	}

	/// The character `ahead` places after the next one, if validated.
	#[inline]
	pub(crate) fn peek(&self, ahead: usize) -> Option<char> {
		self.reader.peek(ahead)
	}

	/// Consume the next character.
	#[inline]
	pub(crate) fn skip(&mut self) {
		self.reader.skip();
	}

	/// Append the next character to `out` and consume it. Nothing at the end.
	pub(crate) fn read(&mut self, out: &mut String) {
		if let Some(c) = self.peek(0) {
			out.push(c);
			self.reader.skip_peeked(c);
		}
	}

	/// Consume one line break. CR, LF and NEL all come out as a line feed, while
	/// LS and PS are kept as they are. Anything that is not a break is left alone.
	pub(crate) fn read_line(&mut self, out: &mut String) {
		match self.peek(0) {
			Some('\r' | '\n' | '\u{85}') => out.push('\n'),
			Some(c @ ('\u{2028}' | '\u{2029}')) => out.push(c),
			_ => return,
		}
		self.reader.skip_line();
	}

	/// An error whose context is what the scanner was reading since `context_mark`,
	/// reported where the reader stands.
	pub(crate) fn scan_error(
		&self,
		context: &'static str,
		context_mark: Mark,
		problem: &'static str,
	) -> Error {
		Error::syntax(problem, self.mark(), Some((context, context_mark)))
	}

	/// An error with no context, reported where the reader stands.
	pub(crate) fn plain_error(&self, problem: &'static str) -> Error {
		Error::syntax(problem, self.mark(), None)
	}

	/// The document marker at the next character, if one starts there: `---`
	/// opens a document and `...` closes one, each only at column zero and
	/// followed by a blank, a break or the end. The caller has required four
	/// characters.
	pub(crate) fn document_indicator(&self) -> Option<TokenKind> {
		if self.mark().column != 0 {
			return None;
		}
		let kind = match (self.peek(0), self.peek(1), self.peek(2)) {
			(Some('-'), Some('-'), Some('-')) => TokenKind::DocumentStart,
			(Some('.'), Some('.'), Some('.')) => TokenKind::DocumentEnd,
			_ => return None,
		};
		is_blankz(self.peek(3)).then_some(kind)
	}

	/// The queue as test lines, each token described, joined by ` ; `.
	#[cfg(test)]
	pub(crate) fn queue_dump(&self) -> String {
		self.tokens
			.iter()
			.map(Token::describe)
			.collect::<Vec<_>>()
			.join(" ; ")
	}
}

impl Scanner<'_> {
	/// The next token, without taking it. `None` once the stream end was taken
	/// or after an error: nothing is produced then.
	pub fn peek_token(&mut self) -> Result<Option<&Token>, Error> {
		if self.stream_end_produced || self.failed {
			return Ok(None);
		}
		if !self.token_available {
			if let Err(error) = self.fetch_more_tokens() {
				self.failed = true;
				return Err(error);
			}
		}
		Ok(self.tokens.front())
	}

	/// Take the next token. `None` once the stream end was taken or after an
	/// error.
	pub fn next_token(&mut self) -> Result<Option<Token>, Error> {
		if self.peek_token()?.is_none() {
			return Ok(None);
		}
		let Some(token) = self.tokens.pop_front() else {
			return Ok(None);
		};
		self.token_available = false;
		self.tokens_parsed = self.tokens_parsed.saturating_add(1);
		if matches!(token.kind, TokenKind::StreamEnd) {
			self.stream_end_produced = true;
		}
		Ok(Some(token))
	}

	/// How many flow collections are open at the next token.
	pub fn flow_level(&self) -> usize {
		self.flow_level
	}

	/// Fetch tokens until the head of the queue may be taken: the queue is empty,
	/// or no simple key that is still possible could turn out to be the head.
	fn fetch_more_tokens(&mut self) -> Result<(), Error> {
		loop {
			let need_more = if self.tokens.is_empty() {
				true
			} else {
				self.stale_simple_keys()?;
				self.key_blocks_head()
			};
			if !need_more {
				break;
			}
			self.fetch_next_token()?;
		}
		self.token_available = true;
		Ok(())
	}

	/// Read the next token, or the start of the stream. The dispatch on the next
	/// character follows libyaml's order, so that a character which could begin
	/// two kinds of token gets the first one in the list.
	fn fetch_next_token(&mut self) -> Result<(), Error> {
		self.require(1)?;
		if !self.stream_start_produced {
			self.start_stream();
			return Ok(());
		}
		self.scan_to_next_token()?;
		self.stale_simple_keys()?;
		let column = self.mark().column;
		self.unroll_indent(Some(column));
		self.require(4)?;
		let Some(c) = self.peek(0) else {
			return self.fetch_stream_end();
		};
		if self.mark().column == 0 && c == '%' {
			return self.fetch_directive();
		}
		if let Some(kind) = self.document_indicator() {
			return self.fetch_document_indicator(kind);
		}
		match c {
			'[' => return self.fetch_flow_collection_start(TokenKind::FlowSequenceStart),
			'{' => return self.fetch_flow_collection_start(TokenKind::FlowMappingStart),
			']' => return self.fetch_flow_collection_end(TokenKind::FlowSequenceEnd),
			'}' => return self.fetch_flow_collection_end(TokenKind::FlowMappingEnd),
			',' => return self.fetch_flow_entry(),
			'-' if is_blankz(self.peek(1)) => return self.fetch_block_entry(),
			'?' if self.flow_level != 0 || is_blankz(self.peek(1)) => return self.fetch_key(),
			':' if self.flow_level != 0 || is_blankz(self.peek(1)) => return self.fetch_value(),
			'*' => return self.fetch_anchor(true),
			'&' => return self.fetch_anchor(false),
			'!' => return self.fetch_tag(),
			'|' | '>' if self.flow_level == 0 => return self.fetch_block_scalar(c == '|'),
			'\'' | '"' => return self.fetch_flow_scalar(c == '\''),
			_ => {}
		}
		if self.plain_scalar_starts(c) {
			return self.fetch_plain_scalar();
		}
		Err(self.scan_error(
			"while scanning for the next token",
			self.mark(),
			"found character that cannot start any token",
		))
	}

	/// Whether a plain scalar begins with `c`. The indicators cannot begin one,
	/// except that `-` may when a non-blank follows it, and in block context `?`
	/// and `:` may when a non-blank follows.
	fn plain_scalar_starts(&self, c: char) -> bool {
		let next = self.peek(1);
		let indicator = matches!(
			c,
			'-' | '?'
				| ':'
				| ','
				| '['
				| ']'
				| '{'
				| '}'
				| '#'
				| '&'
				| '*'
				| '!'
				| '|'
				| '>'
				| '\''
				| '"'
				| '%'
				| '@'
				| '`'
		);
		(!is_blankz(Some(c)) && !indicator)
			|| (c == '-' && !is_blank(next))
			|| (self.flow_level == 0 && matches!(c, '?' | ':') && !is_blankz(next))
	}

	/// Skip the blanks, comments and line breaks that come between tokens. A tab
	/// is skipped only where indentation does not decide, that is in flow
	/// collections or where a simple key may not begin.
	fn scan_to_next_token(&mut self) -> Result<(), Error> {
		loop {
			self.require(1)?;
			self.reader.skip_byte_order_mark()?;
			self.require(1)?;
			loop {
				let c = self.peek(0);
				let tab_counts = self.flow_level != 0 || !self.simple_key_allowed;
				if c != Some(' ') && !(c == Some('\t') && tab_counts) {
					break;
				}
				self.skip();
				self.require(1)?;
			}
			if self.peek(0) == Some('#') {
				while !is_breakz(self.peek(0)) {
					self.skip_comment_run()?;
				}
			}
			if !is_break_char(self.peek(0)) {
				break;
			}
			self.require(2)?;
			self.reader.skip_line();
			if self.flow_level == 0 {
				self.simple_key_allowed = true;
			}
		}
		Ok(())
	}

	/// Skip the next character of a comment, together with the run of printable
	/// ASCII that the reader holds after it, so that a long comment costs one
	/// step per run and not one per character. The run is only taken from the
	/// validated input, and `require` is called again after it.
	fn skip_comment_run(&mut self) -> Result<(), Error> {
		self.require(1)?;
		let run = self
			.reader
			.rest()
			.bytes()
			.take_while(|&byte| byte.is_ascii() && byte != 0 && !is_break(char::from(byte)))
			.count();
		if run == 0 {
			self.skip();
		} else {
			self.reader.skip_run(run);
		}
		self.require(1)
	}

	/// The end of the input: the last line is closed, every block collection is
	/// ended, and `StreamEnd` is queued.
	fn fetch_stream_end(&mut self) -> Result<(), Error> {
		self.reader.finish_last_line();
		self.unroll_indent(None);
		self.remove_simple_key()?;
		self.simple_key_allowed = false;
		self.tokens
			.push_back(Token::at(TokenKind::StreamEnd, self.mark()));
		Ok(())
	}

	/// A `---` or `...` marker: every block collection is ended, and the marker
	/// is queued as a token of three characters.
	fn fetch_document_indicator(&mut self, kind: TokenKind) -> Result<(), Error> {
		self.unroll_indent(None);
		self.remove_simple_key()?;
		self.simple_key_allowed = false;
		let start = self.mark();
		self.skip();
		self.skip();
		self.skip();
		let end = self.mark();
		self.tokens.push_back(Token::new(kind, start, end));
		Ok(())
	}
}

/// A scanner at the start of `input` with `skipped` characters consumed and
/// the stream started, validated four characters ahead.
#[cfg(test)]
pub(crate) fn primed(input: &str, skipped: usize) -> Scanner<'_> {
	let mut scanner = Scanner::new(input, Limits::default());
	scanner
		.require(1)
		.expect("the first character is validated");
	scanner.start_stream();
	for _ in 0..skipped {
		scanner.require(1).expect("the character is validated");
		scanner.skip();
	}
	scanner.require(4).expect("four characters are validated");
	scanner
}

/// Space or tab.
pub(crate) fn is_blank(c: Option<char>) -> bool {
	matches!(c, Some(' ' | '\t'))
}

/// A break, or the end of the input.
pub(crate) fn is_breakz(c: Option<char>) -> bool {
	match c {
		None => true,
		Some(c) => is_break(c),
	}
}

/// A blank, a break, or the end of the input.
pub(crate) fn is_blankz(c: Option<char>) -> bool {
	is_blank(c) || is_breakz(c)
}

/// A break.
pub(crate) fn is_break_char(c: Option<char>) -> bool {
	matches!(c, Some(c) if is_break(c))
}

/// A character of an anchor, an alias or a tag name: ASCII letters, digits,
/// `_` and `-`.
pub(crate) fn is_word(c: Option<char>) -> bool {
	matches!(c, Some(c) if c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
}

/// The tokens of a scanner, each described, then the error if one ends the
/// stream, with the index of the place it was found at.
#[cfg(test)]
pub(crate) fn drain(mut scanner: Scanner<'_>) -> String {
	let mut parts = Vec::new();
	loop {
		match scanner.next_token() {
			Ok(Some(token)) => parts.push(token.describe()),
			Ok(None) => break,
			Err(error) => {
				let index = error
					.location()
					.expect("a scanner error has a place")
					.index();
				parts.push(format!("ERR {error} @{index}"));
				break;
			}
		}
	}
	parts.join(" ; ")
}

/// The tokens of `input` read with `limits`, as `drain` gives them.
#[cfg(test)]
pub(crate) fn dump(input: &str, limits: Limits) -> String {
	drain(Scanner::new(input, limits))
}

/// Check that the first error of the scanner on `input` is the error of the
/// library in use: the same message up to the place, and the same line,
/// column and index. The place is worded differently on purpose, so only the
/// text before " at " is compared as a message.
#[cfg(test)]
pub(crate) fn assert_old_library_agrees(input: &str) {
	let (ours, theirs) = first_refusals(input);
	assert_same_message(input, &ours, &theirs);
	let ours = ours.location().expect("a scanner error has a place");
	let theirs = theirs.location().expect("the library reports a place");
	assert_eq!(
		(ours.line(), ours.column(), ours.index()),
		(theirs.line(), theirs.column(), theirs.index()),
		"place for {input:?}"
	);
}

/// Check only that the scanner and the library in use refuse `input` with the
/// same message. The library in use places some refusals at the start of the
/// document, without a line or a column of the offending character; the
/// scanner keeps the place of the character, so the places are not compared.
#[cfg(test)]
pub(crate) fn assert_old_library_refuses_alike(input: &str) {
	let (ours, theirs) = first_refusals(input);
	assert_same_message(input, &ours, &theirs);
}

#[cfg(test)]
fn first_refusals(input: &str) -> (Error, yaml_serde::Error) {
	let mut scanner = Scanner::new(input, Limits::default());
	let ours = loop {
		match scanner.next_token() {
			Ok(Some(_)) => {}
			Ok(None) => panic!("the scanner reads {input:?} without an error"),
			Err(error) => break error,
		}
	};
	let theirs = yaml_serde::from_str::<yaml_serde::Value>(input)
		.expect_err("the library in use refuses the input");
	(ours, theirs)
}

#[cfg(test)]
fn assert_same_message(input: &str, ours: &Error, theirs: &yaml_serde::Error) {
	let message = |text: String| text.split(" at ").next().unwrap_or_default().to_string();
	assert_eq!(
		message(ours.to_string()),
		message(theirs.to_string()),
		"message for {input:?}"
	);
}

#[cfg(test)]
#[path = "mod_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "bom_tests.rs"]
mod bom_tests;
