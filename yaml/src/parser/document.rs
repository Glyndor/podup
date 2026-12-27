//! The documents of the stream: their start, their end and their directives.
//! Follows libyaml's `parser.c`; see `yaml/LICENSE-libyaml`.

use crate::error::Error;
use crate::scanner::TokenKind;

use super::{empty_scalar, Event, EventKind, Parser, State, TagDirective};

/// The `%YAML` version of a document, if one is written, and its `%TAG`
/// directives in the order they are written.
type Directives = (Option<(u32, u32)>, Vec<TagDirective>);

impl Parser<'_> {
	/// The start of a document, or the end of the stream. `implicit` is the
	/// start that follows the stream start or a document ended without `...`:
	/// there the `---` may be left out.
	pub(crate) fn document_start(&mut self, implicit: bool) -> Result<Event, Error> {
		if !implicit {
			while matches!(self.peek()?.kind, TokenKind::DocumentEnd) {
				self.skip()?;
			}
		}
		let (start, end, is_end, is_marker) = {
			let token = self.peek()?;
			(
				token.start,
				token.end,
				matches!(token.kind, TokenKind::StreamEnd),
				matches!(
					token.kind,
					TokenKind::VersionDirective { .. }
						| TokenKind::TagDirective { .. }
						| TokenKind::DocumentStart
				),
			)
		};
		if implicit && !is_marker && !is_end {
			self.process_directives()?;
			self.states.push(State::DocumentEnd);
			self.state = State::BlockNode;
			let kind = EventKind::DocumentStart {
				version: None,
				tags: Vec::new(),
				implicit: true,
			};
			return Ok(Event::new(kind, start, start));
		}
		if is_end {
			self.state = State::End;
			self.skip()?;
			return Ok(Event::new(EventKind::StreamEnd, start, end));
		}
		let (version, tags) = self.process_directives()?;
		let (at, is_document, marker_end) = {
			let token = self.peek()?;
			(
				token.start,
				matches!(token.kind, TokenKind::DocumentStart),
				token.end,
			)
		};
		if !is_document {
			return Err(Error::syntax(
				"did not find expected <document start>",
				at,
				None,
			));
		}
		self.states.push(State::DocumentEnd);
		self.state = State::DocumentContent;
		self.skip()?;
		let kind = EventKind::DocumentStart {
			version,
			tags,
			implicit: false,
		};
		Ok(Event::new(kind, start, marker_end))
	}

	/// The content of a document. Where nothing is written, the content is an
	/// empty scalar at the next token, which is left to the next state.
	pub(crate) fn document_content(&mut self) -> Result<Event, Error> {
		let (start, empty) = {
			let token = self.peek()?;
			(
				token.start,
				matches!(
					token.kind,
					TokenKind::VersionDirective { .. }
						| TokenKind::TagDirective { .. }
						| TokenKind::DocumentStart
						| TokenKind::DocumentEnd
						| TokenKind::StreamEnd
				),
			)
		};
		if empty {
			self.state = self.pop_state()?;
			return Ok(empty_scalar(start));
		}
		self.node(true, false)
	}

	/// The end of a document: a `...` when one is written, and in either case
	/// the tag handles of the document are forgotten.
	pub(crate) fn document_end(&mut self) -> Result<Event, Error> {
		let (start, token_end, explicit) = {
			let token = self.peek()?;
			(
				token.start,
				token.end,
				matches!(token.kind, TokenKind::DocumentEnd),
			)
		};
		let end = if explicit {
			self.skip()?;
			token_end
		} else {
			start
		};
		self.tags.clear();
		self.state = State::DocumentStart;
		Ok(Event::new(
			EventKind::DocumentEnd {
				implicit: !explicit,
			},
			start,
			end,
		))
	}

	/// The directives in front of a document, in any order. The `%YAML` version
	/// is kept once; each `%TAG` is declared in the table, and the defaults are
	/// added after them, so a document may redeclare a default handle.
	fn process_directives(&mut self) -> Result<Directives, Error> {
		let mut version = None;
		let mut written = Vec::new();
		loop {
			let is_directive = matches!(
				self.peek()?.kind,
				TokenKind::VersionDirective { .. } | TokenKind::TagDirective { .. }
			);
			if !is_directive {
				break;
			}
			let token = self.take()?;
			match token.kind {
				TokenKind::VersionDirective { major, minor } => {
					if version.is_some() {
						return Err(Error::syntax(
							"found duplicate %YAML directive",
							token.start,
							None,
						));
					}
					if major != 1 || (minor != 1 && minor != 2) {
						return Err(Error::syntax(
							"found incompatible YAML document",
							token.start,
							None,
						));
					}
					version = Some((major, minor));
				}
				TokenKind::TagDirective { handle, prefix } => {
					if !self.tags.declare(&handle, &prefix) {
						return Err(Error::syntax(
							"found duplicate %TAG directive",
							token.start,
							None,
						));
					}
					written.push(TagDirective { handle, prefix });
				}
				_ => {}
			}
		}
		self.tags.add_defaults();
		Ok((version, written))
	}
}

#[cfg(test)]
#[path = "document_tests.rs"]
mod tests;
