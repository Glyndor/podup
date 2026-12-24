//! The quoted scalars of the scanner: text between single or double quotes, with
//! the escapes of double quotes and the folding of line breaks in both styles.
//! Follows libyaml's `scanner.c`; see `yaml/LICENSE-libyaml`.

use super::fold::fold_breaks;
use crate::error::{Error, Mark};
use crate::scanner::{is_blank, is_blankz, is_break_char, ScalarStyle, Scanner, Token, TokenKind};

const SCALAR_CONTEXT: &str = "while scanning a quoted scalar";
const ESCAPE_CONTEXT: &str = "while parsing a quoted scalar";
const INVALID_ESCAPE: &str = "found invalid Unicode character escape code";

/// The character a single-character escape stands for, given the character after
/// the backslash. `None` for anything that is not one of them.
fn simple_escape(c: Option<char>) -> Option<char> {
	Some(match c? {
		'0' => '\0',
		'a' => '\u{7}',
		'b' => '\u{8}',
		't' | '\t' => '\t',
		'n' => '\n',
		'v' => '\u{b}',
		'f' => '\u{c}',
		'r' => '\r',
		'e' => '\u{1b}',
		' ' => ' ',
		'"' => '"',
		'/' => '/',
		'\\' => '\\',
		'N' => '\u{85}',
		'_' => '\u{a0}',
		'L' => '\u{2028}',
		'P' => '\u{2029}',
		_ => return None,
	})
}

impl Scanner<'_> {
	/// The quoted scalar that begins at the quote: a possible simple key may begin
	/// here, and no `:` may follow a key on the same token. The caller has
	/// required the quote.
	pub(crate) fn fetch_flow_scalar(&mut self, single: bool) -> Result<(), Error> {
		self.save_simple_key()?;
		self.simple_key_allowed = false;
		let token = self.scan_flow_scalar(single)?;
		self.tokens.push_back(token);
		Ok(())
	}

	/// Read a quoted scalar up to its closing quote, and return it as a token.
	/// Text is copied as it is read. Line breaks inside the quotes are folded:
	/// one break between two lines of text becomes a space, and each empty line
	/// becomes a line feed.
	fn scan_flow_scalar(&mut self, single: bool) -> Result<Token, Error> {
		let start = self.mark();
		let quote = if single { '\'' } else { '"' };
		self.skip();
		let mut value = String::new();
		let mut leading_break = String::new();
		let mut trailing_breaks = String::new();
		let mut whitespaces = String::new();
		loop {
			self.require(4)?;
			if self.document_indicator().is_some() {
				return Err(self.scan_error(
					SCALAR_CONTEXT,
					start,
					"found unexpected document indicator",
				));
			}
			if self.peek(0).is_none() {
				return Err(self.scan_error(
					SCALAR_CONTEXT,
					start,
					"found unexpected end of stream",
				));
			}
			self.require(2)?;
			let mut leading_blanks = false;
			while !is_blankz(self.peek(0)) {
				let c = self.peek(0);
				if single && c == Some('\'') && self.peek(1) == Some('\'') {
					value.push('\'');
					self.skip();
					self.skip();
				} else if c == Some(quote) {
					break;
				} else if !single && c == Some('\\') && is_break_char(self.peek(1)) {
					// An escaped break joins the two lines: neither break is text.
					self.require(3)?;
					self.skip();
					self.reader.skip_line();
					leading_blanks = true;
					break;
				} else if !single && c == Some('\\') {
					self.scan_escape(start, &mut value)?;
				} else {
					self.read(&mut value);
				}
				self.require(2)?;
			}
			self.require(1)?;
			if self.peek(0) == Some(quote) {
				break;
			}
			while is_blank(self.peek(0)) || is_break_char(self.peek(0)) {
				if is_blank(self.peek(0)) {
					// Blanks at the end of a line are not text, but blanks in the
					// middle of a line are kept until the next character is read.
					if leading_blanks {
						self.skip();
					} else {
						self.read(&mut whitespaces);
					}
				} else {
					self.require(2)?;
					if leading_blanks {
						self.read_line(&mut trailing_breaks);
					} else {
						whitespaces.clear();
						self.read_line(&mut leading_break);
						leading_blanks = true;
					}
				}
				self.require(1)?;
			}
			if leading_blanks {
				fold_breaks(&mut leading_break, &mut trailing_breaks, &mut value);
			} else {
				value.push_str(&whitespaces);
				whitespaces.clear();
			}
		}
		self.skip();
		let style = if single {
			ScalarStyle::SingleQuoted
		} else {
			ScalarStyle::DoubleQuoted
		};
		let end = self.mark();
		Ok(Token::new(TokenKind::Scalar { value, style }, start, end))
	}

	/// Read the escape at the backslash into `value`. A single-character escape
	/// is two characters; `\x`, `\u` and `\U` are followed by two, four or eight
	/// hexadecimal digits. Errors are placed at the escape, or at its first digit.
	fn scan_escape(&mut self, start: Mark, value: &mut String) -> Result<(), Error> {
		let digits = match self.peek(1) {
			Some('x') => Some(2),
			Some('u') => Some(4),
			Some('U') => Some(8),
			_ => None,
		};
		if let Some(width) = digits {
			return self.scan_hex_escape(start, width, value);
		}
		let Some(decoded) = simple_escape(self.peek(1)) else {
			return Err(self.scan_error(ESCAPE_CONTEXT, start, "found unknown escape character"));
		};
		value.push(decoded);
		self.skip();
		self.skip();
		Ok(())
	}

	/// Read a `\x`, `\u` or `\U` escape of `width` digits into `value`. The
	/// digits are checked before any of them is consumed, so the error is placed
	/// at the first digit.
	fn scan_hex_escape(
		&mut self,
		start: Mark,
		width: usize,
		value: &mut String,
	) -> Result<(), Error> {
		self.skip();
		self.skip();
		self.require(width)?;
		let mut code: u32 = 0;
		for ahead in 0..width {
			let Some(digit) = self.peek(ahead).and_then(|c| c.to_digit(16)) else {
				return Err(self.scan_error(
					ESCAPE_CONTEXT,
					start,
					"did not find expected hexadecimal number",
				));
			};
			code = code
				.checked_mul(16)
				.and_then(|shifted| shifted.checked_add(digit))
				.ok_or_else(|| self.scan_error(ESCAPE_CONTEXT, start, INVALID_ESCAPE))?;
		}
		let Some(c) = char::from_u32(code) else {
			return Err(self.scan_error(ESCAPE_CONTEXT, start, INVALID_ESCAPE));
		};
		value.push(c);
		for _ in 0..width {
			self.skip();
		}
		Ok(())
	}
}

#[cfg(test)]
#[path = "quoted_tests.rs"]
mod tests;
