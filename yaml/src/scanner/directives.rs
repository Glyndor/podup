//! The directives of the scanner: `%YAML` with its version, and `%TAG` with its
//! handle and prefix. Follows libyaml's `scanner.c`; see `yaml/LICENSE-libyaml`.

use super::{is_blank, is_blankz, is_break_char, is_breakz, is_word, Scanner, Token, TokenKind};
use crate::error::{Error, Mark};
use crate::limits::VERSION_DIGITS;

const DIRECTIVE_CONTEXT: &str = "while scanning a directive";
const YAML_CONTEXT: &str = "while scanning a %YAML directive";
const TAG_VALUE_CONTEXT: &str = "while scanning a %TAG directive";
const LONG_VERSION: &str = "found extremely long version number";

impl Scanner<'_> {
	/// The `%` at the start of a line. Like a document marker it ends every block
	/// collection and any simple key, and no key may begin after it.
	pub(crate) fn fetch_directive(&mut self) -> Result<(), Error> {
		self.unroll_indent(None);
		self.remove_simple_key()?;
		self.simple_key_allowed = false;
		let token = self.scan_directive()?;
		self.tokens.push_back(token);
		Ok(())
	}

	/// The directive whose `%` is the next character: its name, its value, and
	/// the end of its line. A name that is not `YAML` or `TAG` is refused.
	fn scan_directive(&mut self) -> Result<Token, Error> {
		let start = self.mark();
		self.skip();
		let name = self.scan_directive_name(start)?;
		let kind = match name.as_str() {
			"YAML" => {
				let (major, minor) = self.scan_version(start)?;
				TokenKind::VersionDirective { major, minor }
			}
			"TAG" => {
				let (handle, prefix) = self.scan_tag_directive_value(start)?;
				TokenKind::TagDirective { handle, prefix }
			}
			_ => {
				return Err(self.scan_error(
					DIRECTIVE_CONTEXT,
					start,
					"found unknown directive name",
				));
			}
		};
		let end = self.mark();
		self.skip_directive_end(start)?;
		Ok(Token::new(kind, start, end))
	}

	/// The name after the `%`: word characters, which must end at a blank or a
	/// break, so that `%YAML!` is refused rather than read as a name.
	fn scan_directive_name(&mut self, start: Mark) -> Result<String, Error> {
		let mut name = String::new();
		self.require(1)?;
		while is_word(self.peek(0)) {
			self.read(&mut name);
			self.require(1)?;
		}
		if name.is_empty() {
			return Err(self.scan_error(
				DIRECTIVE_CONTEXT,
				start,
				"could not find expected directive name",
			));
		}
		if !is_blankz(self.peek(0)) {
			return Err(self.scan_error(
				DIRECTIVE_CONTEXT,
				start,
				"found unexpected non-alphabetical character",
			));
		}
		Ok(name)
	}

	/// The rest of a directive's line: blanks, an optional comment, and the line
	/// break, which is consumed. Anything else on the line is an error.
	fn skip_directive_end(&mut self, start: Mark) -> Result<(), Error> {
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
			return Err(self.scan_error(
				DIRECTIVE_CONTEXT,
				start,
				"did not find expected comment or line break",
			));
		}
		if is_break_char(self.peek(0)) {
			self.require(2)?;
			self.reader.skip_line();
		}
		Ok(())
	}

	/// The version of a `%YAML` directive: `major.minor`, each a run of digits.
	/// Which versions are supported is for the parser to decide.
	fn scan_version(&mut self, start: Mark) -> Result<(u32, u32), Error> {
		self.require(1)?;
		while is_blank(self.peek(0)) {
			self.skip();
			self.require(1)?;
		}
		let major = self.scan_version_number(start)?;
		self.require(1)?;
		if self.peek(0) != Some('.') {
			return Err(self.scan_error(
				YAML_CONTEXT,
				start,
				"did not find expected digit or '.' character",
			));
		}
		self.skip();
		let minor = self.scan_version_number(start)?;
		Ok((major, minor))
	}

	/// A run of digits in a version, at most `VERSION_DIGITS` of them. The value
	/// is built as the digits are read, and the digit that would make the number
	/// too long is refused before it is consumed.
	fn scan_version_number(&mut self, start: Mark) -> Result<u32, Error> {
		let mut value: u32 = 0;
		let mut length: usize = 0;
		loop {
			self.require(1)?;
			let Some(digit) = self.peek(0).and_then(|c| c.to_digit(10)) else {
				break;
			};
			if length == VERSION_DIGITS {
				return Err(self.scan_error(YAML_CONTEXT, start, LONG_VERSION));
			}
			let Some(next) = value.checked_mul(10).and_then(|v| v.checked_add(digit)) else {
				return Err(self.scan_error(YAML_CONTEXT, start, LONG_VERSION));
			};
			value = next;
			length = length.saturating_add(1);
			self.skip();
		}
		if length == 0 {
			return Err(self.scan_error(
				YAML_CONTEXT,
				start,
				"did not find expected version number",
			));
		}
		Ok(value)
	}

	/// The handle and the prefix of a `%TAG` directive. The prefix is kept as
	/// bytes, because its `%XX` escapes may spell bytes that are not UTF-8, and it
	/// is cut at its first NUL.
	fn scan_tag_directive_value(&mut self, start: Mark) -> Result<(String, Vec<u8>), Error> {
		self.require(1)?;
		while is_blank(self.peek(0)) {
			self.skip();
			self.require(1)?;
		}
		let handle = self.scan_tag_handle(true, start)?;
		self.require(1)?;
		if !is_blank(self.peek(0)) {
			return Err(self.scan_error(
				TAG_VALUE_CONTEXT,
				start,
				"did not find expected whitespace",
			));
		}
		while is_blank(self.peek(0)) {
			self.skip();
			self.require(1)?;
		}
		let mut prefix = self.scan_tag_uri(true, true, "", start)?;
		self.require(1)?;
		if !is_blankz(self.peek(0)) {
			return Err(self.scan_error(
				TAG_VALUE_CONTEXT,
				start,
				"did not find expected whitespace or line break",
			));
		}
		if let Some(nul) = prefix.iter().position(|&byte| byte == 0) {
			prefix.truncate(nul);
		}
		Ok((handle, prefix))
	}
}

#[cfg(test)]
#[path = "directives_tests.rs"]
mod tests;
