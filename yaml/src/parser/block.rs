//! The block collections: sequences, indentless sequences and mappings. Follows
//! libyaml's `parser.c`; see `yaml/LICENSE-libyaml`.

use crate::error::Error;
use crate::scanner::TokenKind;

use super::{empty_scalar, Event, EventKind, Parser, State};

impl Parser<'_> {
	/// One entry of a block sequence, or its end. `first` is the entry that
	/// opens the sequence, whose start token is taken here.
	pub(crate) fn block_sequence_entry(&mut self, first: bool) -> Result<Event, Error> {
		if first {
			self.enter_collection()?;
		}
		let (start, end, is_entry, is_end) = {
			let token = self.peek()?;
			(
				token.start,
				token.end,
				matches!(token.kind, TokenKind::BlockEntry),
				matches!(token.kind, TokenKind::BlockEnd),
			)
		};
		if is_entry {
			self.skip()?;
			let empty = matches!(
				self.peek()?.kind,
				TokenKind::BlockEntry | TokenKind::BlockEnd
			);
			if empty {
				self.state = State::BlockSequenceEntry;
				return Ok(empty_scalar(end));
			}
			self.states.push(State::BlockSequenceEntry);
			return self.node(true, false);
		}
		if is_end {
			self.state = self.pop_state()?;
			self.pop_mark()?;
			self.skip()?;
			return Ok(Event::new(EventKind::SequenceEnd, start, end));
		}
		Err(self.collection_error(
			"while parsing a block collection",
			"did not find expected '-' indicator",
			start,
		))
	}

	/// One entry of a sequence written at the indentation of its mapping key.
	/// Any other token ends the sequence, and nothing is consumed for it.
	pub(crate) fn indentless_sequence_entry(&mut self) -> Result<Event, Error> {
		let (start, end, is_entry) = {
			let token = self.peek()?;
			(
				token.start,
				token.end,
				matches!(token.kind, TokenKind::BlockEntry),
			)
		};
		if !is_entry {
			self.state = self.pop_state()?;
			return Ok(Event::new(EventKind::SequenceEnd, start, start));
		}
		self.skip()?;
		let empty = matches!(
			self.peek()?.kind,
			TokenKind::BlockEntry | TokenKind::Key | TokenKind::Value | TokenKind::BlockEnd
		);
		if empty {
			self.state = State::IndentlessSequenceEntry;
			return Ok(empty_scalar(end));
		}
		self.states.push(State::IndentlessSequenceEntry);
		self.node(true, false)
	}

	/// One key of a block mapping, or its end. `first` is the key that opens
	/// the mapping, whose start token is taken here.
	pub(crate) fn block_mapping_key(&mut self, first: bool) -> Result<Event, Error> {
		if first {
			self.enter_collection()?;
		}
		let (start, end, is_key, is_end) = {
			let token = self.peek()?;
			(
				token.start,
				token.end,
				matches!(token.kind, TokenKind::Key),
				matches!(token.kind, TokenKind::BlockEnd),
			)
		};
		if is_key {
			self.skip()?;
			let empty = matches!(
				self.peek()?.kind,
				TokenKind::Key | TokenKind::Value | TokenKind::BlockEnd
			);
			if empty {
				self.state = State::BlockMappingValue;
				return Ok(empty_scalar(end));
			}
			self.states.push(State::BlockMappingValue);
			return self.node(true, true);
		}
		if is_end {
			self.state = self.pop_state()?;
			self.pop_mark()?;
			self.skip()?;
			return Ok(Event::new(EventKind::MappingEnd, start, end));
		}
		Err(self.collection_error(
			"while parsing a block mapping",
			"did not find expected key",
			start,
		))
	}

	/// The value of a block mapping entry. Without a `:` the value is an empty
	/// scalar at the next token, and the key state reads that token.
	pub(crate) fn block_mapping_value(&mut self) -> Result<Event, Error> {
		let (start, end, is_value) = {
			let token = self.peek()?;
			(
				token.start,
				token.end,
				matches!(token.kind, TokenKind::Value),
			)
		};
		if !is_value {
			self.state = State::BlockMappingKey;
			return Ok(empty_scalar(start));
		}
		self.skip()?;
		let empty = matches!(
			self.peek()?.kind,
			TokenKind::Key | TokenKind::Value | TokenKind::BlockEnd
		);
		if empty {
			self.state = State::BlockMappingKey;
			return Ok(empty_scalar(end));
		}
		self.states.push(State::BlockMappingKey);
		self.node(true, true)
	}
}

#[cfg(test)]
#[path = "block_tests.rs"]
mod tests;
