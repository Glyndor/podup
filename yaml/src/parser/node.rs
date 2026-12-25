//! A node: its anchor and tag, then its content. Follows libyaml's `parser.c`;
//! see `yaml/LICENSE-libyaml`.

use crate::error::{Error, Mark};
use crate::scanner::{ScalarStyle, TokenKind};

use super::{no_token, CollectionStyle, Event, EventKind, Parser, State, Tag};

/// The anchor and the tag written before a node, and the span they cover.
struct Properties {
	anchor: Option<String>,
	/// Handle and suffix, not yet resolved.
	tag: Option<(String, Vec<u8>)>,
	/// Where the tag token starts.
	tag_mark: Mark,
	start: Mark,
	end: Mark,
}

/// What follows the properties.
enum Content {
	Scalar,
	Sequence(CollectionStyle, State),
	Mapping(CollectionStyle, State),
	Nothing,
}

impl Parser<'_> {
	/// One node: an alias, or the properties and the content of a node. `block`
	/// is whether block collections may start here; `indentless` whether a
	/// `-` at the current indentation starts a sequence.
	pub(crate) fn node(&mut self, block: bool, indentless: bool) -> Result<Event, Error> {
		if matches!(self.peek()?.kind, TokenKind::Alias { .. }) {
			let token = self.take()?;
			let TokenKind::Alias { name } = token.kind else {
				return Err(no_token(self.scanner.mark()));
			};
			self.state = self.pop_state()?;
			return Ok(Event::new(
				EventKind::Alias { anchor: name },
				token.start,
				token.end,
			));
		}
		let Properties {
			anchor,
			tag,
			tag_mark,
			start,
			end,
		} = self.properties()?;
		let (content_start, content_end, content) = {
			let token = self.peek()?;
			let content = match token.kind {
				TokenKind::BlockEntry if indentless => {
					Content::Sequence(CollectionStyle::Block, State::IndentlessSequenceEntry)
				}
				TokenKind::Scalar { .. } => Content::Scalar,
				TokenKind::FlowSequenceStart => {
					Content::Sequence(CollectionStyle::Flow, State::FlowSequenceFirstEntry)
				}
				TokenKind::FlowMappingStart => {
					Content::Mapping(CollectionStyle::Flow, State::FlowMappingFirstKey)
				}
				TokenKind::BlockSequenceStart if block => {
					Content::Sequence(CollectionStyle::Block, State::BlockSequenceFirstEntry)
				}
				TokenKind::BlockMappingStart if block => {
					Content::Mapping(CollectionStyle::Block, State::BlockMappingFirstKey)
				}
				_ => Content::Nothing,
			};
			(token.start, token.end, content)
		};
		let tag = match tag {
			None => None,
			Some((handle, suffix)) => {
				Some(self.tags.resolve(&handle, suffix).ok_or_else(|| {
					Error::syntax(
						"found undefined tag handle",
						tag_mark,
						Some(("while parsing a node", start)),
					)
				})?)
			}
		};
		let implicit = tag.as_ref().is_none_or(Tag::is_empty);
		match content {
			Content::Sequence(style, next) => {
				self.state = next;
				let kind = EventKind::SequenceStart {
					anchor,
					tag,
					implicit,
					style,
				};
				Ok(Event::new(kind, start, content_end))
			}
			Content::Mapping(style, next) => {
				self.state = next;
				let kind = EventKind::MappingStart {
					anchor,
					tag,
					implicit,
					style,
				};
				Ok(Event::new(kind, start, content_end))
			}
			Content::Scalar => {
				let token = self.take()?;
				let TokenKind::Scalar { value, style } = token.kind else {
					return Err(no_token(self.scanner.mark()));
				};
				let plain_implicit = (style == ScalarStyle::Plain && tag.is_none())
					|| tag.as_ref().is_some_and(Tag::is_bang);
				let quoted_implicit = !plain_implicit && tag.is_none();
				self.state = self.pop_state()?;
				let kind = EventKind::Scalar {
					anchor,
					tag,
					value,
					style,
					plain_implicit,
					quoted_implicit,
				};
				Ok(Event::new(kind, start, content_end))
			}
			Content::Nothing if anchor.is_some() || tag.is_some() => {
				self.state = self.pop_state()?;
				let kind = EventKind::Scalar {
					anchor,
					tag,
					value: String::new(),
					style: ScalarStyle::Plain,
					plain_implicit: implicit,
					quoted_implicit: false,
				};
				Ok(Event::new(kind, start, end))
			}
			Content::Nothing => {
				let context = if block {
					"while parsing a block node"
				} else {
					"while parsing a flow node"
				};
				Err(Error::syntax(
					"did not find expected node content",
					content_start,
					Some((context, start)),
				))
			}
		}
	}

	/// The anchor and the tag before a node, in either order, at most one of
	/// each. Anything more is left for the state that reads the next token.
	fn properties(&mut self) -> Result<Properties, Error> {
		let at = self.peek()?.start;
		let mut props = Properties {
			anchor: None,
			tag: None,
			tag_mark: Mark::default(),
			start: at,
			end: at,
		};
		if self.take_anchor(&mut props)? {
			self.take_tag(&mut props)?;
		} else if self.take_tag(&mut props)? {
			self.take_anchor(&mut props)?;
		}
		Ok(props)
	}

	/// Take an anchor if one is next. `false` when the next token is not one.
	fn take_anchor(&mut self, into: &mut Properties) -> Result<bool, Error> {
		if !matches!(self.peek()?.kind, TokenKind::Anchor { .. }) {
			return Ok(false);
		}
		let token = self.take()?;
		let TokenKind::Anchor { name } = token.kind else {
			return Err(no_token(self.scanner.mark()));
		};
		into.anchor = Some(name);
		into.end = token.end;
		Ok(true)
	}

	/// Take a tag if one is next. `false` when the next token is not one.
	fn take_tag(&mut self, into: &mut Properties) -> Result<bool, Error> {
		if !matches!(self.peek()?.kind, TokenKind::Tag { .. }) {
			return Ok(false);
		}
		let token = self.take()?;
		let TokenKind::Tag { handle, suffix } = token.kind else {
			return Err(no_token(self.scanner.mark()));
		};
		into.tag = Some((handle, suffix));
		into.tag_mark = token.start;
		into.end = token.end;
		Ok(true)
	}
}

#[cfg(test)]
#[path = "node_tests.rs"]
mod tests;
