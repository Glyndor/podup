//! The flow collections of the scanner: the brackets `[`, `{`, `]` and `}`, and
//! the `,` between their entries. Follows libyaml's `scanner.c`; see
//! `yaml/LICENSE-libyaml`.

use super::{Scanner, Token, TokenKind};
use crate::error::{Error, FLOW_DEPTH_EXCEEDED};

impl Scanner<'_> {
	/// Open one more flow level. The level is refused when the ceiling of
	/// `Limits::flow_depth` is already reached, and the error is placed at the
	/// bracket that would open it. The depth is a counter, so nothing recurses.
	fn increase_flow_level(&mut self) -> Result<(), Error> {
		if self
			.limits
			.flow_depth
			.is_some_and(|max| self.flow_level >= max)
		{
			return Err(Error::limit(FLOW_DEPTH_EXCEEDED, Some(self.mark())));
		}
		self.push_flow_key();
		self.flow_level = self.flow_level.saturating_add(1);
		Ok(())
	}

	/// Close one flow level and the candidate key that belonged to it. Nothing
	/// is closed when no flow collection is open.
	fn decrease_flow_level(&mut self) {
		if self.flow_level != 0 {
			self.flow_level = self.flow_level.saturating_sub(1);
			self.pop_flow_key();
		}
	}

	/// Consume the character at the reader and queue it as a token of one
	/// character.
	fn push_one_character(&mut self, kind: TokenKind) {
		let start = self.mark();
		self.skip();
		let end = self.mark();
		self.tokens.push_back(Token::new(kind, start, end));
	}

	/// The `[` or `{` that opens a flow collection of `kind`. The caller has
	/// required the character. A simple key may begin here, and the first token
	/// inside the collection may begin one too.
	pub(crate) fn fetch_flow_collection_start(&mut self, kind: TokenKind) -> Result<(), Error> {
		self.save_simple_key()?;
		self.increase_flow_level()?;
		self.simple_key_allowed = true;
		self.push_one_character(kind);
		Ok(())
	}

	/// The `]` or `}` that closes a flow collection of `kind`. The bracket is
	/// not checked against the one that opened the collection: the parser does
	/// that.
	pub(crate) fn fetch_flow_collection_end(&mut self, kind: TokenKind) -> Result<(), Error> {
		self.remove_simple_key()?;
		self.decrease_flow_level();
		self.simple_key_allowed = false;
		self.push_one_character(kind);
		Ok(())
	}

	/// The `,` between two entries of a flow collection. The caller has required
	/// the character.
	pub(crate) fn fetch_flow_entry(&mut self) -> Result<(), Error> {
		self.remove_simple_key()?;
		self.simple_key_allowed = true;
		self.push_one_character(TokenKind::FlowEntry);
		Ok(())
	}
}

#[cfg(test)]
#[path = "flow_tests.rs"]
mod tests;
