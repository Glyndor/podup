//! The block structure of the scanner: the indentation of block collections and
//! the indicators `-`, `?` and `:` that open their entries. Follows libyaml's
//! `scanner.c`; see `yaml/LICENSE-libyaml`.

use super::{Scanner, Token, TokenKind};
use crate::error::{Error, Mark};

impl Scanner<'_> {
	/// Open a block collection at `column` when the current indentation is
	/// shallower. A collection that began before a simple key is inserted at the
	/// token `number`, so that its start comes before the key's first token.
	/// Inside flow collections indentation means nothing, so nothing happens.
	pub(crate) fn roll_indent(
		&mut self,
		column: usize,
		number: Option<usize>,
		kind: TokenKind,
		mark: Mark,
	) {
		if self.flow_level != 0 {
			return;
		}
		if self.indent < Some(column) {
			self.indents.push(self.indent);
			self.indent = Some(column);
			let token = Token::at(kind, mark);
			match number {
				None => self.tokens.push_back(token),
				Some(number) => {
					let at = number
						.saturating_sub(self.tokens_parsed)
						.min(self.tokens.len());
					self.tokens.insert(at, token);
				}
			}
		}
	}

	/// Close every block collection deeper than `column`, one `BlockEnd` for
	/// each. `None` closes them all. Inside flow collections nothing is closed.
	pub(crate) fn unroll_indent(&mut self, column: Option<usize>) {
		if self.flow_level != 0 {
			return;
		}
		while self.indent > column {
			let mark = self.mark();
			self.tokens.push_back(Token::at(TokenKind::BlockEnd, mark));
			self.indent = self.indents.pop().flatten();
		}
	}

	/// The `-` of a block sequence entry. The caller has required the character.
	pub(crate) fn fetch_block_entry(&mut self) -> Result<(), Error> {
		if self.flow_level == 0 {
			if !self.simple_key_allowed {
				return Err(
					self.plain_error("block sequence entries are not allowed in this context")
				);
			}
			let mark = self.mark();
			self.roll_indent(mark.column, None, TokenKind::BlockSequenceStart, mark);
		}
		self.remove_simple_key()?;
		self.simple_key_allowed = true;
		let start = self.mark();
		self.skip();
		let end = self.mark();
		self.tokens
			.push_back(Token::new(TokenKind::BlockEntry, start, end));
		Ok(())
	}

	/// The `?` that introduces an explicit mapping key. The caller has required
	/// the character.
	pub(crate) fn fetch_key(&mut self) -> Result<(), Error> {
		if self.flow_level == 0 {
			if !self.simple_key_allowed {
				return Err(self.plain_error("mapping keys are not allowed in this context"));
			}
			let mark = self.mark();
			self.roll_indent(mark.column, None, TokenKind::BlockMappingStart, mark);
		}
		self.remove_simple_key()?;
		self.simple_key_allowed = self.flow_level == 0;
		let start = self.mark();
		self.skip();
		let end = self.mark();
		self.tokens
			.push_back(Token::new(TokenKind::Key, start, end));
		Ok(())
	}

	/// The `:` of a mapping value. When a simple key is waiting for its `:`, the
	/// key is confirmed: its `Key` token and the mapping start are inserted before
	/// it. Otherwise the `:` opens a mapping of its own, or is an error where a
	/// mapping value is not allowed. The caller has required the character.
	pub(crate) fn fetch_value(&mut self) -> Result<(), Error> {
		let key = self.simple_keys.last().copied().unwrap_or_default();
		if key.possible {
			let at = key
				.token_number
				.saturating_sub(self.tokens_parsed)
				.min(self.tokens.len());
			self.tokens.insert(at, Token::at(TokenKind::Key, key.mark));
			self.roll_indent(
				key.mark.column,
				Some(key.token_number),
				TokenKind::BlockMappingStart,
				key.mark,
			);
			if let Some(last) = self.simple_keys.last_mut() {
				last.possible = false;
			}
			self.simple_key_allowed = false;
		} else {
			if self.flow_level == 0 {
				if !self.simple_key_allowed {
					return Err(self.plain_error("mapping values are not allowed in this context"));
				}
				let mark = self.mark();
				self.roll_indent(mark.column, None, TokenKind::BlockMappingStart, mark);
			}
			self.simple_key_allowed = self.flow_level == 0;
		}
		let start = self.mark();
		self.skip();
		let end = self.mark();
		self.tokens
			.push_back(Token::new(TokenKind::Value, start, end));
		Ok(())
	}
}

#[cfg(test)]
#[path = "indent_tests.rs"]
mod tests;
