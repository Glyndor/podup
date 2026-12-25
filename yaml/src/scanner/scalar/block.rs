//! The block scalars of the scanner: the literal `|` and the folded `>`, with
//! their chomping and indentation indicators. Follows libyaml's `scanner.c`; see
//! `yaml/LICENSE-libyaml`.

use crate::error::{Error, Mark};
use crate::scanner::{is_blank, is_break_char, is_breakz, ScalarStyle, Scanner, Token, TokenKind};

const SCALAR_CONTEXT: &str = "while scanning a block scalar";
const ZERO_INDENT: &str = "found an indentation indicator equal to 0";
const EXPECTED_BREAK: &str = "did not find expected comment or line break";
const TAB_INDENT: &str = "found a tab character where an indentation space is expected";

/// What happens to the line breaks at the end of a block scalar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Chomping {
	/// One line break is kept, and the empty lines after the scalar are dropped.
	Clip,
	/// Every line break is kept, the empty lines after the scalar too.
	Keep,
	/// No line break is kept.
	Strip,
}

/// The chomping indicator that a character spells, if it is one.
fn chomping_of(c: Option<char>) -> Option<Chomping> {
	match c? {
		'+' => Some(Chomping::Keep),
		'-' => Some(Chomping::Strip),
		_ => None,
	}
}

impl Scanner<'_> {
	/// The block scalar that begins at `|` or `>`. It cannot be a simple key, so
	/// a candidate before it is given up, and a key may begin on the token after
	/// it. The caller has required the indicator.
	pub(crate) fn fetch_block_scalar(&mut self, literal: bool) -> Result<(), Error> {
		self.remove_simple_key()?;
		self.simple_key_allowed = true;
		let token = self.scan_block_scalar(literal)?;
		self.tokens.push_back(token);
		Ok(())
	}

	/// Read a block scalar from its indicator to the line where its content ends,
	/// and return it as a token. The indentation of the content is the given one,
	/// or else that of its first non-empty line. Each character is read once.
	fn scan_block_scalar(&mut self, literal: bool) -> Result<Token, Error> {
		let start = self.mark();
		self.skip();
		self.require(1)?;
		let (chomping, increment) = self.block_scalar_header(start)?;
		self.require(1)?;
		while is_blank(self.peek(0)) {
			self.skip();
			self.require(1)?;
		}
		if self.peek(0) == Some('#') {
			while !is_breakz(self.peek(0)) {
				self.skip();
				self.require(1)?;
			}
		}
		if !is_breakz(self.peek(0)) {
			return Err(self.scan_error(SCALAR_CONTEXT, start, EXPECTED_BREAK));
		}
		if self.peek(0).is_some() {
			self.require(2)?;
			self.reader.skip_line();
		}
		let mut end_mark = self.mark();
		// Zero means the indentation is not known yet: it is taken from the first
		// non-empty line of the content.
		let mut indent = 0;
		if increment > 0 {
			indent = self
				.indent
				.map_or(increment, |parent| parent.saturating_add(increment));
		}
		let mut value = String::new();
		let mut leading_break = String::new();
		let mut trailing_breaks = String::new();
		let mut leading_blank = false;
		self.block_scalar_breaks(&mut indent, &mut trailing_breaks, start, &mut end_mark)?;
		self.require(1)?;
		while self.mark().column == indent && self.peek(0).is_some() {
			let trailing_blank = is_blank(self.peek(0));
			// Between two lines of plain text a single line break folds to a space;
			// an empty line in between is kept as a line feed instead.
			if !literal && leading_break.starts_with('\n') && !leading_blank && !trailing_blank {
				if trailing_breaks.is_empty() {
					value.push(' ');
				}
				leading_break.clear();
			} else {
				value.push_str(&leading_break);
				leading_break.clear();
			}
			value.push_str(&trailing_breaks);
			trailing_breaks.clear();
			leading_blank = is_blank(self.peek(0));
			self.require(1)?;
			while !is_breakz(self.peek(0)) {
				self.read(&mut value);
				self.require(1)?;
			}
			self.require(2)?;
			self.read_line(&mut leading_break);
			self.block_scalar_breaks(&mut indent, &mut trailing_breaks, start, &mut end_mark)?;
			self.require(1)?;
		}
		if chomping != Chomping::Strip {
			value.push_str(&leading_break);
		}
		if chomping == Chomping::Keep {
			value.push_str(&trailing_breaks);
		}
		let style = if literal {
			ScalarStyle::Literal
		} else {
			ScalarStyle::Folded
		};
		Ok(Token::new(
			TokenKind::Scalar { value, style },
			start,
			end_mark,
		))
	}

	/// The indicators after `|` or `>`: a chomping sign and an indentation digit,
	/// in either order. The digit is 1 to 9; a zero is refused.
	fn block_scalar_header(&mut self, start: Mark) -> Result<(Chomping, usize), Error> {
		self.require(1)?;
		if let Some(chomping) = chomping_of(self.peek(0)) {
			self.skip();
			let increment = self.read_increment(start)?;
			return Ok((chomping, increment));
		}
		let increment = self.read_increment(start)?;
		self.require(1)?;
		let mut chomping = Chomping::Clip;
		if let Some(kind) = chomping_of(self.peek(0)) {
			chomping = kind;
			self.skip();
		}
		Ok((chomping, increment))
	}

	/// The indentation digit of a block scalar header, or 0 when there is none.
	fn read_increment(&mut self, start: Mark) -> Result<usize, Error> {
		self.require(1)?;
		match self.peek(0) {
			Some('0') => Err(self.scan_error(SCALAR_CONTEXT, start, ZERO_INDENT)),
			Some(c @ '1'..='9') => {
				self.skip();
				Ok(c.to_digit(10)
					.and_then(|digit| usize::try_from(digit).ok())
					.unwrap_or(0))
			}
			_ => Ok(0),
		}
	}

	/// Read the empty lines before the next content line, and the indentation
	/// spaces of that line. Their line breaks go to `breaks`. While the indentation
	/// is not known, it is set here: the longest run of leading spaces seen, but
	/// at least one more than the parent's, and at least one.
	fn block_scalar_breaks(
		&mut self,
		indent: &mut usize,
		breaks: &mut String,
		start: Mark,
		end_mark: &mut Mark,
	) -> Result<(), Error> {
		let mut max_indent = 0;
		*end_mark = self.mark();
		loop {
			self.require(1)?;
			while (*indent == 0 || self.mark().column < *indent) && self.peek(0) == Some(' ') {
				self.skip();
				self.require(1)?;
			}
			max_indent = max_indent.max(self.mark().column);
			if (*indent == 0 || self.mark().column < *indent) && self.peek(0) == Some('\t') {
				return Err(self.scan_error(SCALAR_CONTEXT, start, TAB_INDENT));
			}
			if !is_break_char(self.peek(0)) {
				break;
			}
			self.require(2)?;
			self.read_line(breaks);
			*end_mark = self.mark();
		}
		if *indent == 0 {
			let parent = self.indent.map_or(0, |parent| parent.saturating_add(1));
			*indent = max_indent.max(parent).max(1);
		}
		Ok(())
	}
}

#[cfg(test)]
#[path = "block_tests.rs"]
mod tests;
