//! The events of the parser, the units a document is built from. Follows
//! libyaml's `parser.c`; see `yaml/LICENSE-libyaml`.

use crate::error::Mark;
use crate::scanner::ScalarStyle;

use super::Tag;

/// How a collection was written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CollectionStyle {
	/// By indentation.
	Block,
	/// Between brackets or braces, a single pair inside a flow sequence included.
	Flow,
}

/// A `%TAG` directive as it was written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TagDirective {
	/// The handle, such as `!e!`.
	pub handle: String,
	/// What the handle stands for, as bytes.
	pub prefix: Vec<u8>,
}

/// What an event is, with the data it carries. A tag is the whole tag, its
/// handle already replaced by the prefix, as bytes: `%XX` escapes may spell
/// bytes that are not UTF-8.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EventKind {
	/// The start of the stream.
	StreamStart,
	/// The end of the stream.
	StreamEnd,
	/// The start of a document.
	DocumentStart {
		/// The version of a `%YAML` directive.
		version: Option<(u32, u32)>,
		/// The `%TAG` directives written for this document.
		tags: Vec<TagDirective>,
		/// Whether there was no `---`.
		implicit: bool,
	},
	/// The end of a document.
	DocumentEnd {
		/// Whether there was no `...`.
		implicit: bool,
	},
	/// A reference to an anchored node.
	Alias {
		/// The name of the anchor.
		anchor: String,
	},
	/// A scalar.
	Scalar {
		/// The anchor of the node.
		anchor: Option<String>,
		/// The tag of the node.
		tag: Option<Tag>,
		/// The text, after escapes and folding.
		value: String,
		/// The style it was written in.
		style: ScalarStyle,
		/// Whether the tag may be left out when the scalar is written plain.
		plain_implicit: bool,
		/// Whether the tag may be left out when the scalar is written quoted.
		quoted_implicit: bool,
	},
	/// The start of a sequence.
	SequenceStart {
		/// The anchor of the node.
		anchor: Option<String>,
		/// The tag of the node.
		tag: Option<Tag>,
		/// Whether there is no tag, or an empty one.
		implicit: bool,
		/// How it was written.
		style: CollectionStyle,
	},
	/// The end of a sequence.
	SequenceEnd,
	/// The start of a mapping.
	MappingStart {
		/// The anchor of the node.
		anchor: Option<String>,
		/// The tag of the node.
		tag: Option<Tag>,
		/// Whether there is no tag, or an empty one.
		implicit: bool,
		/// How it was written.
		style: CollectionStyle,
	},
	/// The end of a mapping.
	MappingEnd,
}

/// An event and the span of the text it was read from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
	/// What the event is.
	pub kind: EventKind,
	/// Where the event begins.
	pub start: Mark,
	/// Where the event ends.
	pub end: Mark,
}

impl Event {
	/// An event that spans from `start` to `end`.
	pub fn new(kind: EventKind, start: Mark, end: Mark) -> Self {
		Self { kind, start, end }
	}
}

#[cfg(test)]
impl Event {
	/// The event as one test line: its name and data, then its span.
	pub(crate) fn describe(&self) -> String {
		let body = match &self.kind {
			EventKind::StreamStart => "+STR".to_owned(),
			EventKind::StreamEnd => "-STR".to_owned(),
			EventKind::DocumentStart {
				version,
				tags,
				implicit,
			} => {
				let mut out = String::from("+DOC");
				if !implicit {
					out.push_str(" ---");
				}
				if let Some((major, minor)) = version {
					out.push_str(&format!(" %YAML {major}.{minor}"));
				}
				for tag in tags {
					let prefix = String::from_utf8_lossy(&tag.prefix);
					out.push_str(&format!(" %TAG {} {prefix}", tag.handle));
				}
				out
			}
			EventKind::DocumentEnd { implicit: true } => "-DOC".to_owned(),
			EventKind::DocumentEnd { implicit: false } => "-DOC ...".to_owned(),
			EventKind::Alias { anchor } => format!("=ALI *{anchor}"),
			EventKind::Scalar {
				anchor,
				tag,
				value,
				style,
				plain_implicit,
				quoted_implicit,
			} => {
				let mut out = format!("=VAL{} {style:?} {value:?}", properties(anchor, tag));
				if *plain_implicit {
					out.push_str(" p");
				}
				if *quoted_implicit {
					out.push_str(" q");
				}
				out
			}
			EventKind::SequenceStart {
				anchor,
				tag,
				implicit,
				style,
			} => collection("+SEQ", " []", anchor, tag, *implicit, *style),
			EventKind::SequenceEnd => "-SEQ".to_owned(),
			EventKind::MappingStart {
				anchor,
				tag,
				implicit,
				style,
			} => collection("+MAP", " {}", anchor, tag, *implicit, *style),
			EventKind::MappingEnd => "-MAP".to_owned(),
		};
		let (start, end) = (self.start, self.end);
		format!(
			"{body} {}:{}:{}-{}:{}:{}",
			start.line, start.column, start.index, end.line, end.column, end.index
		)
	}
}

#[cfg(test)]
fn properties(anchor: &Option<String>, tag: &Option<Tag>) -> String {
	let mut out = String::new();
	if let Some(anchor) = anchor {
		out.push_str(&format!(" &{anchor}"));
	}
	if let Some(tag) = tag {
		out.push_str(&format!(" <{}>", String::from_utf8_lossy(&tag.to_bytes())));
	}
	out
}

#[cfg(test)]
fn collection(
	name: &str,
	flow: &str,
	anchor: &Option<String>,
	tag: &Option<Tag>,
	implicit: bool,
	style: CollectionStyle,
) -> String {
	let mut out = name.to_owned();
	if style == CollectionStyle::Flow {
		out.push_str(flow);
	}
	out.push_str(&properties(anchor, tag));
	if !implicit {
		out.push_str(" explicit");
	}
	out
}

#[cfg(test)]
#[path = "event_tests.rs"]
mod tests;
