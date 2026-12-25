//! The tokens of the scanner, the units a YAML text is read as before parsing.
//!
//! Follows libyaml's `scanner.c` for the kinds and the marks; see
//! `yaml/LICENSE-libyaml`.

use crate::error::Mark;

/// The style a scalar was written in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScalarStyle {
	/// Written without quotes or block indicators.
	Plain,
	/// Between single quotes.
	SingleQuoted,
	/// Between double quotes.
	DoubleQuoted,
	/// Introduced by `|`, with its line breaks kept.
	Literal,
	/// Introduced by `>`, with its line breaks folded.
	Folded,
}

/// What a token is, with the data it carries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TokenKind {
	/// The start of the stream.
	StreamStart,
	/// The end of the stream.
	StreamEnd,
	/// A `---` marker, or the start of a document without one.
	DocumentStart,
	/// A `...` marker, or the end of a document without one.
	DocumentEnd,
	/// The start of a block sequence.
	BlockSequenceStart,
	/// The start of a block mapping.
	BlockMappingStart,
	/// The end of a block collection.
	BlockEnd,
	/// A `-` that introduces an entry of a block sequence.
	BlockEntry,
	/// A `[`.
	FlowSequenceStart,
	/// A `{`.
	FlowMappingStart,
	/// A `]`.
	FlowSequenceEnd,
	/// A `}`.
	FlowMappingEnd,
	/// A `,` between the entries of a flow collection.
	FlowEntry,
	/// A `?`, or the start of an implicit key.
	Key,
	/// A `:` that follows a key.
	Value,
	/// An alias, written `*name`.
	Alias {
		/// The name, without the `*`.
		name: String,
	},
	/// An anchor, written `&name`.
	Anchor {
		/// The name, without the `&`.
		name: String,
	},
	/// A tag, written as a handle and a suffix.
	Tag {
		/// The handle, such as `!` or `!!`.
		handle: String,
		/// The suffix, as bytes, because `%XX` escapes may spell bytes that are not UTF-8.
		suffix: Vec<u8>,
	},
	/// A scalar and the style it was written in.
	Scalar {
		/// The text of the scalar, after its escapes are resolved.
		value: String,
		/// The style the scalar was written in.
		style: ScalarStyle,
	},
	/// A `%YAML` directive.
	VersionDirective {
		/// The major version number.
		major: u32,
		/// The minor version number.
		minor: u32,
	},
	/// A `%TAG` directive.
	TagDirective {
		/// The handle the directive defines.
		handle: String,
		/// The prefix the handle stands for, as bytes.
		prefix: Vec<u8>,
	},
}

/// A token and the span of the text it was read from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
	/// What the token is.
	pub kind: TokenKind,
	/// Where the token begins.
	pub start: Mark,
	/// Where the token ends.
	pub end: Mark,
}

impl Token {
	/// A token that spans from `start` to `end`.
	pub fn new(kind: TokenKind, start: Mark, end: Mark) -> Self {
		Self { kind, start, end }
	}

	/// A token at one position, with an empty span.
	pub fn at(kind: TokenKind, mark: Mark) -> Self {
		Self::new(kind, mark, mark)
	}
}

#[cfg(test)]
impl Token {
	/// The token as one test line: its name and data, then its span.
	pub(crate) fn describe(&self) -> String {
		let name = match &self.kind {
			TokenKind::Alias { name } => format!("Alias({name:?})"),
			TokenKind::Anchor { name } => format!("Anchor({name:?})"),
			TokenKind::Tag { handle, suffix } => {
				format!("Tag({handle:?},{:?})", String::from_utf8_lossy(suffix))
			}
			TokenKind::Scalar { value, style } => format!("Scalar({style:?},{value:?})"),
			TokenKind::VersionDirective { major, minor } => {
				format!("VersionDirective({major},{minor})")
			}
			TokenKind::TagDirective { handle, prefix } => {
				format!(
					"TagDirective({handle:?},{:?})",
					String::from_utf8_lossy(prefix)
				)
			}
			// The unit variants print their own name in `Debug`.
			other => format!("{other:?}"),
		};
		let (start, end) = (self.start, self.end);
		format!(
			"{name} {}:{}:{}-{}:{}:{}",
			start.line, start.column, start.index, end.line, end.column, end.index
		)
	}
}

#[cfg(test)]
#[path = "token_tests.rs"]
mod tests;
