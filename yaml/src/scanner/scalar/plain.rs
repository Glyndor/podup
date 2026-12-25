//! The plain scalars of the scanner: text that is not quoted and does not start
//! with an indicator, and that may run over several lines. Follows libyaml's
//! `scanner.c`; see `yaml/LICENSE-libyaml`.

use super::fold::fold_breaks;
use crate::error::{Error, Mark};
use crate::scanner::{is_blank, is_blankz, is_break_char, ScalarStyle, Scanner, Token, TokenKind};

const PLAIN_CONTEXT: &str = "while scanning a plain scalar";
const TAB_CONTEXT: &str = "found a tab character that violates indentation";

/// Whether `c` is an indicator of a flow collection, which ends a plain scalar
/// inside one.
fn is_flow_indicator(c: Option<char>) -> bool {
	matches!(c, Some(',' | '[' | ']' | '{' | '}'))
}

/// Whether `byte` may be read as part of the text of a plain scalar without the
/// per-character checks of `read_text`. Each of these bytes is an ASCII letter,
/// a digit, or a punctuation mark that `read_text` never tests, in any context:
/// the indicators that do end or change a plain scalar, `: # ? , [ ] { } *`,
/// are left out, and so are the blanks, the breaks and every byte that is not
/// ASCII.
fn is_plain_run_byte(byte: u8) -> bool {
	byte.is_ascii_alphanumeric()
		|| matches!(
			byte,
			b'_' | b'-'
				| b'.'
				| b'/'
				| b'@'
				| b'='
				| b'+'
				| b'%'
				| b'~'
				| b'$'
				| b'('
				| b')'
				| b'&'
				| b';'
				| b'<'
				| b'>'
				| b'^'
				| b'|'
				| b'!'
				| b'\''
				| b'"'
				| b'`'
		)
}

/// The blanks and line breaks read after the last text of a plain scalar. They
/// stay out of the value until the next character is read: a single break
/// between two lines becomes a space, and each empty line becomes a line feed.
#[derive(Default)]
struct Gap {
	/// Whether a line break was read after the last text.
	leading_blanks: bool,
	/// The first line break, kept until it is known how it folds.
	leading_break: String,
	/// The line breaks after the first one.
	trailing_breaks: String,
	/// The blanks of the line of the last text, when no break follows them.
	whitespaces: String,
}

impl Gap {
	/// Fold the gap into `value` when it holds anything that the next text
	/// follows, and empty it.
	fn fold_for_text(&mut self, value: &mut String) {
		if self.leading_blanks || !self.whitespaces.is_empty() {
			self.fold_into(value);
		}
	}

	/// Fold the gap into `value` and empty it. Blanks of a line without a break
	/// are kept as they are; a break is folded by `fold_breaks`, which quoted
	/// scalars use too.
	fn fold_into(&mut self, value: &mut String) {
		if !self.leading_blanks {
			value.push_str(&self.whitespaces);
			self.whitespaces.clear();
			return;
		}
		fold_breaks(&mut self.leading_break, &mut self.trailing_breaks, value);
		self.leading_blanks = false;
	}
}

impl Scanner<'_> {
	/// The plain scalar that begins at the next character. A simple key may begin
	/// here, and no `:` may follow it on the same token. The caller has checked
	/// that a plain scalar starts at the character.
	pub(crate) fn fetch_plain_scalar(&mut self) -> Result<(), Error> {
		self.save_simple_key()?;
		self.simple_key_allowed = false;
		let token = self.scan_plain_scalar(true)?;
		self.tokens.push_back(token);
		Ok(())
	}

	/// Read a plain scalar and return it as a token. The scalar ends at a `:` that
	/// is followed by a blank, at a `#` after a blank, at a document marker, or at
	/// a line that is indented less than the enclosing collection. In flow
	/// collections the flow indicators end it too. `runs` says whether `read_text`
	/// takes the runs of bytes that need no check; the shipped path always does,
	/// and the tests read without them to compare the two.
	fn scan_plain_scalar(&mut self, runs: bool) -> Result<Token, Error> {
		let start = self.mark();
		let indent = self.indent.map_or(0, |parent| parent.saturating_add(1));
		let mut end = start;
		let mut value = String::new();
		let mut gap = Gap::default();
		loop {
			self.require(4)?;
			if self.document_indicator().is_some() || self.peek(0) == Some('#') {
				break;
			}
			end = self.read_text(start, &mut value, &mut gap, end, runs)?;
			if !(is_blank(self.peek(0)) || is_break_char(self.peek(0))) {
				break;
			}
			self.read_gap(start, indent, &mut gap)?;
			if self.flow_level == 0 && self.mark().column < indent {
				break;
			}
		}
		if gap.leading_blanks {
			self.simple_key_allowed = true;
		}
		Ok(Token::new(
			TokenKind::Scalar {
				value,
				style: ScalarStyle::Plain,
			},
			start,
			end,
		))
	}

	/// Read the text of a plain scalar up to the blank, break or indicator that
	/// ends it. The gap before the text is folded into `value` first. With `runs`,
	/// the longest run of bytes that need no check is taken before the loop. Returns
	/// the place after the last character read, or `end` when none was read.
	fn read_text(
		&mut self,
		start: Mark,
		value: &mut String,
		gap: &mut Gap,
		mut end: Mark,
		runs: bool,
	) -> Result<Mark, Error> {
		let rest = self.reader.rest();
		let run = if runs {
			rest.as_bytes()
				.iter()
				.take_while(|&&byte| is_plain_run_byte(byte))
				.count()
		} else {
			0
		};
		if run > 0 {
			gap.fold_for_text(value);
			value.push_str(rest.get(..run).unwrap_or_default());
			self.reader.skip_run(run);
			end = self.mark();
			self.require(2)?;
		}
		while !is_blankz(self.peek(0)) {
			let c = self.peek(0);
			let next = self.peek(1);
			if self.flow_level != 0
				&& c == Some(':')
				&& (is_flow_indicator(next) || next == Some('?'))
			{
				return Err(self.scan_error(PLAIN_CONTEXT, start, "found unexpected ':'"));
			}
			if c == Some(':') && is_blankz(next) {
				break;
			}
			if self.flow_level != 0 && is_flow_indicator(c) {
				break;
			}
			gap.fold_for_text(value);
			self.read(value);
			end = self.mark();
			self.require(2)?;
		}
		Ok(end)
	}

	/// Read the blanks and line breaks that follow a text into `gap`. A tab that
	/// starts a line indented less than `indent` is an error, because the scalar
	/// would continue on a line the indentation has ended.
	fn read_gap(&mut self, start: Mark, indent: usize, gap: &mut Gap) -> Result<(), Error> {
		self.require(1)?;
		while is_blank(self.peek(0)) || is_break_char(self.peek(0)) {
			if is_blank(self.peek(0)) {
				let tab_violates =
					gap.leading_blanks && self.mark().column < indent && self.peek(0) == Some('\t');
				if tab_violates {
					return Err(self.scan_error(PLAIN_CONTEXT, start, TAB_CONTEXT));
				}
				if gap.leading_blanks {
					self.skip();
				} else {
					self.read(&mut gap.whitespaces);
				}
			} else {
				self.require(2)?;
				if gap.leading_blanks {
					self.read_line(&mut gap.trailing_breaks);
				} else {
					gap.whitespaces.clear();
					self.read_line(&mut gap.leading_break);
					gap.leading_blanks = true;
				}
			}
			self.require(1)?;
		}
		Ok(())
	}
}

#[cfg(test)]
#[path = "plain_tests.rs"]
mod tests;
