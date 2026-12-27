//! The flow collections, a single pair inside a flow sequence included. Follows
//! libyaml's `parser.c`; see `yaml/LICENSE-libyaml`.

use crate::error::Error;
use crate::scanner::TokenKind;

use super::{empty_scalar, CollectionStyle, Event, EventKind, Parser, State};

impl Parser<'_> {
	/// One entry of a flow sequence, or its end. `first` is the entry that
	/// opens the sequence, whose `[` is taken here. Each entry after the first
	/// is preceded by a `,`.
	pub(crate) fn flow_sequence_entry(&mut self, first: bool) -> Result<Event, Error> {
		if first {
			self.enter_collection()?;
		}
		let (start, is_close) = {
			let token = self.peek()?;
			(
				token.start,
				matches!(token.kind, TokenKind::FlowSequenceEnd),
			)
		};
		if !is_close {
			if !first {
				if !matches!(self.peek()?.kind, TokenKind::FlowEntry) {
					return Err(self.collection_error(
						"while parsing a flow sequence",
						"did not find expected ',' or ']'",
						start,
					));
				}
				self.skip()?;
			}
			let (key_start, key_end, is_key, at_close) = {
				let token = self.peek()?;
				(
					token.start,
					token.end,
					matches!(token.kind, TokenKind::Key),
					matches!(token.kind, TokenKind::FlowSequenceEnd),
				)
			};
			if is_key {
				self.state = State::FlowSequenceEntryMappingKey;
				self.skip()?;
				let kind = EventKind::MappingStart {
					anchor: None,
					tag: None,
					implicit: true,
					style: CollectionStyle::Flow,
				};
				return Ok(Event::new(kind, key_start, key_end));
			}
			if !at_close {
				self.states.push(State::FlowSequenceEntry);
				return self.node(false, false);
			}
		}
		self.state = self.pop_state()?;
		self.pop_mark()?;
		let token = self.take()?;
		Ok(Event::new(EventKind::SequenceEnd, token.start, token.end))
	}

	/// The key of a single pair inside a flow sequence, such as `[a: b]`. A
	/// `?` with nothing after it takes the `,` or `]` that follows, and the
	/// empty key sits at the end of that token.
	pub(crate) fn single_pair_key(&mut self) -> Result<Event, Error> {
		let (end, empty) = {
			let token = self.peek()?;
			(
				token.end,
				matches!(
					token.kind,
					TokenKind::Value | TokenKind::FlowEntry | TokenKind::FlowSequenceEnd
				),
			)
		};
		if !empty {
			self.states.push(State::FlowSequenceEntryMappingValue);
			return self.node(false, false);
		}
		self.skip()?;
		self.state = State::FlowSequenceEntryMappingValue;
		Ok(empty_scalar(end))
	}

	/// The value of a single pair inside a flow sequence. Without a `:` the
	/// value is an empty scalar at the next token.
	pub(crate) fn single_pair_value(&mut self) -> Result<Event, Error> {
		if matches!(self.peek()?.kind, TokenKind::Value) {
			self.skip()?;
			let more = !matches!(
				self.peek()?.kind,
				TokenKind::FlowEntry | TokenKind::FlowSequenceEnd
			);
			if more {
				self.states.push(State::FlowSequenceEntryMappingEnd);
				return self.node(false, false);
			}
		}
		let start = self.peek()?.start;
		self.state = State::FlowSequenceEntryMappingEnd;
		Ok(empty_scalar(start))
	}

	/// The end of a single pair. It is an empty event that takes no token.
	pub(crate) fn single_pair_end(&mut self) -> Result<Event, Error> {
		let start = self.peek()?.start;
		self.state = State::FlowSequenceEntry;
		Ok(Event::new(EventKind::MappingEnd, start, start))
	}

	/// One key of a flow mapping, or its end. `first` is the key that opens
	/// the mapping, whose `{` is taken here. Each key after the first is
	/// preceded by a `,`.
	pub(crate) fn flow_mapping_key(&mut self, first: bool) -> Result<Event, Error> {
		if first {
			self.enter_collection()?;
		}
		let (start, is_close) = {
			let token = self.peek()?;
			(token.start, matches!(token.kind, TokenKind::FlowMappingEnd))
		};
		if !is_close {
			if !first {
				if !matches!(self.peek()?.kind, TokenKind::FlowEntry) {
					return Err(self.collection_error(
						"while parsing a flow mapping",
						"did not find expected ',' or '}'",
						start,
					));
				}
				self.skip()?;
			}
			let (is_key, at_close) = {
				let token = self.peek()?;
				(
					matches!(token.kind, TokenKind::Key),
					matches!(token.kind, TokenKind::FlowMappingEnd),
				)
			};
			if is_key {
				self.skip()?;
				let (head, more) = {
					let token = self.peek()?;
					(
						token.start,
						!matches!(
							token.kind,
							TokenKind::Value | TokenKind::FlowEntry | TokenKind::FlowMappingEnd
						),
					)
				};
				if more {
					self.states.push(State::FlowMappingValue);
					return self.node(false, false);
				}
				self.state = State::FlowMappingValue;
				return Ok(empty_scalar(head));
			}
			if !at_close {
				self.states.push(State::FlowMappingEmptyValue);
				return self.node(false, false);
			}
		}
		self.state = self.pop_state()?;
		self.pop_mark()?;
		let token = self.take()?;
		Ok(Event::new(EventKind::MappingEnd, token.start, token.end))
	}

	/// The value of a flow mapping entry. `empty` is the entry whose key had no
	/// `:` at all; its value is an empty scalar that takes no token.
	pub(crate) fn flow_mapping_value(&mut self, empty: bool) -> Result<Event, Error> {
		let start = self.peek()?.start;
		if empty {
			self.state = State::FlowMappingKey;
			return Ok(empty_scalar(start));
		}
		if matches!(self.peek()?.kind, TokenKind::Value) {
			self.skip()?;
			let more = !matches!(
				self.peek()?.kind,
				TokenKind::FlowEntry | TokenKind::FlowMappingEnd
			);
			if more {
				self.states.push(State::FlowMappingKey);
				return self.node(false, false);
			}
		}
		let head = self.peek()?.start;
		self.state = State::FlowMappingKey;
		Ok(empty_scalar(head))
	}
}

#[cfg(test)]
#[path = "flow_tests.rs"]
mod tests;
