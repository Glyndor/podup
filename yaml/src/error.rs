//! The error of the YAML reader and writer, with the position it names.
//!
//! The message forms are those of `yaml_serde` (`src/error.rs` and
//! `src/libyaml/error.rs`); see `yaml/LICENSE-libyaml`.

use std::fmt;

use serde::de::{Expected, Unexpected};

use crate::locate::Step;

/// A character the reader refuses.
pub const CONTROL_CHARACTERS: &str = "control characters are not allowed";
/// A byte order mark opens a line after the first character of the stream.
pub const BYTE_ORDER_MARK_AFTER_START: &str =
	"a byte order mark is only allowed at the start of the file";
/// An alias names an anchor the document does not define.
pub const UNKNOWN_ANCHOR: &str = "unknown anchor";
/// A visitor went deeper than the depth ceiling.
pub const RECURSION_LIMIT_EXCEEDED: &str = "recursion limit exceeded";
/// Aliases were followed more often than the document allows.
pub const REPETITION_LIMIT_EXCEEDED: &str = "repetition limit exceeded";
/// What the aliases expand to is over the node or byte ceiling.
pub const EXPANSION_LIMIT_EXCEEDED: &str = "alias expansion limit exceeded";
/// Flow collections are nested deeper than allowed.
pub const FLOW_DEPTH_EXCEEDED: &str = "flow nesting limit exceeded";
/// The document holds more alias tokens than allowed.
pub const ALIAS_LIMIT_EXCEEDED: &str = "alias limit exceeded";
/// A single document was asked for and the stream holds more.
pub const MORE_THAN_ONE_DOCUMENT: &str =
	"deserializing from YAML containing more than one document is not supported";
/// A visitor asked for more than the document holds.
pub const END_OF_STREAM: &str = "EOF while parsing a value";
/// The tags of a document that declares handles are over the byte ceiling.
pub const TAG_BYTES_LIMIT_EXCEEDED: &str = "tag expansion limit exceeded";
/// A document that uses aliases is over the size ceiling.
pub const ALIAS_DOCUMENT_BYTES_EXCEEDED: &str = "alias document size limit exceeded";
/// A mapping names the same key more than once.
pub const KEY_WRITTEN_TWICE: &str = "the key is written twice";
/// A key the reader does not take.
pub const UNKNOWN_KEY: &str = "unknown key";
/// A word outside the set the key takes.
pub const UNKNOWN_WORD: &str = "not one of the accepted values";
/// A mapping lacks a key it needs.
pub const MISSING_KEY: &str = "a required key is missing";

/// A position counted from zero: byte offset, line, and column in characters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mark {
	/// Byte offset.
	pub index: usize,
	/// Line.
	pub line: usize,
	/// Column, in characters.
	pub column: usize,
}

impl Mark {
	/// Line 0, column 0, which a message leaves out.
	fn is_start(self) -> bool {
		self.line == 0 && self.column == 0
	}
}

impl fmt::Display for Mark {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		if self.is_start() {
			write!(f, "position {}", self.index)
		} else {
			write!(
				f,
				"line {} column {}",
				self.line.saturating_add(1),
				self.column.saturating_add(1)
			)
		}
	}
}

/// Where an error is, with line and column counted from one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Location {
	index: usize,
	line: usize,
	column: usize,
}

impl Location {
	/// Byte offset, counted from zero. A character error has index 0, as the
	/// library in use reports it: its offset is only in the message.
	pub fn index(&self) -> usize {
		self.index
	}

	/// Line, counted from one.
	pub fn line(&self) -> usize {
		self.line
	}

	/// Column in characters, counted from one.
	pub fn column(&self) -> usize {
		self.column
	}
}

impl From<Mark> for Location {
	fn from(mark: Mark) -> Self {
		Location {
			index: mark.index,
			line: mark.line.saturating_add(1),
			column: mark.column.saturating_add(1),
		}
	}
}

/// What went wrong, broadly.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
	/// The text is not YAML the reader accepts.
	Syntax,
	/// The document does not fit what was asked of it.
	Value,
	/// A ceiling was passed.
	Limit,
	/// A message from a serde implementation.
	Custom,
}

/// An error of reading or writing YAML.
#[derive(Clone, Debug)]
pub struct Error(Box<Inner>);

/// One step of a key path: a mapping key, a sequence index, or a key that is
/// not text (shown as `?`, as the value itself is never shown).
#[derive(Clone, Debug)]
pub(crate) enum Segment {
	Key(String),
	Index(usize),
	Unknown,
}

/// The text of a serde message. A message about a value (`invalid type:
/// string "..."`) carries the value in its text, so the Debug form leaves the
/// text out and shows only that there is one; the Display form is serde's.
#[derive(Clone)]
pub(crate) struct Text {
	text: String,
	carries_value: bool,
}

impl Text {
	fn plain(text: String) -> Self {
		Text {
			text,
			carries_value: false,
		}
	}

	fn with_value(text: String) -> Self {
		Text {
			text,
			carries_value: true,
		}
	}
}

impl fmt::Debug for Text {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		if self.carries_value {
			f.write_str("<message about a value, omitted>")
		} else {
			fmt::Debug::fmt(&self.text, f)
		}
	}
}

/// The kind of value a visitor expected, from a closed set. The words of
/// [`Wanted::phrase`] are the only ones a message shows about the value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Wanted {
	/// A sequence.
	List,
	/// A mapping or a struct.
	Mapping,
	/// A string.
	Text,
	/// An integer or a float.
	Number,
	/// A boolean.
	Boolean,
}

impl Wanted {
	/// The words that follow `expected` in a message.
	pub fn phrase(self) -> &'static str {
		match self {
			Wanted::List => "a list",
			Wanted::Mapping => "a mapping",
			Wanted::Text => "text",
			Wanted::Number => "a number",
			Wanted::Boolean => "true or false",
		}
	}

	/// The kind named by a serde expectation, such as `a sequence` or
	/// `u16`. An expectation that names no kind gives none.
	fn classify(expectation: &str) -> Option<Self> {
		let text = expectation.trim();
		let number = |t: &str| {
			matches!(
				t,
				"integer" | "an integer" | "number" | "f32" | "f64" | "usize" | "isize"
			) || (t.len() >= 2
				&& (t.starts_with('u') || t.starts_with('i'))
				&& t[1..].chars().all(|c| c.is_ascii_digit()))
		};
		if text.starts_with("struct ") {
			Some(Wanted::Mapping)
		} else if matches!(text, "a sequence" | "sequence") {
			Some(Wanted::List)
		} else if matches!(text, "a map" | "map") {
			Some(Wanted::Mapping)
		} else if matches!(text, "a string" | "string" | "a str" | "str") {
			Some(Wanted::Text)
		} else if matches!(text, "a boolean" | "boolean" | "bool") {
			Some(Wanted::Boolean)
		} else if number(text) {
			Some(Wanted::Number)
		} else {
			None
		}
	}
}

#[derive(Clone, Debug)]
enum Inner {
	Character {
		problem: &'static str,
		offset: usize,
	},
	Syntax {
		problem: &'static str,
		mark: Mark,
		context: Option<(&'static str, Mark)>,
	},
	/// A message of serde or of a visitor. `at` is the position and key path
	/// the reader gave it; `trail` is the path a value-tree reader built from
	/// the keys and indexes it went through, which has no position. `wanted` is
	/// the kind of value the visitor took, when its expectation names one.
	Custom {
		message: Text,
		at: Option<(Mark, String)>,
		trail: Vec<Segment>,
		wanted: Option<Wanted>,
		/// A constant saying why, set where the message itself is not one.
		reason: Option<&'static str>,
	},
	Value {
		message: &'static str,
		mark: Option<Mark>,
	},
	Limit {
		message: &'static str,
		mark: Option<Mark>,
	},
}

impl Error {
	/// An error known only by its byte offset. Its location is index 0, line 1,
	/// column 1, as the library in use reports it; the offset is in the message.
	pub fn character(problem: &'static str, offset: usize) -> Self {
		Error(Box::new(Inner::Character { problem, offset }))
	}

	/// A scanner or parser error at `mark`, with what was being read.
	pub fn syntax(
		problem: &'static str,
		mark: Mark,
		context: Option<(&'static str, Mark)>,
	) -> Self {
		Error(Box::new(Inner::Syntax {
			problem,
			mark,
			context,
		}))
	}

	/// An error carrying a message of a serde implementation, with no position.
	pub fn message(message: String) -> Self {
		Error(Box::new(Inner::Custom {
			message: Text::plain(message),
			at: None,
			trail: Vec::new(),
			wanted: None,
			reason: None,
		}))
	}

	/// The refusal of a key that is already in its mapping.
	pub(crate) fn duplicate(message: String) -> Self {
		Error::with_reason(Text::plain(message), KEY_WRITTEN_TWICE)
	}

	/// A serde message kept for readers of the YAML crate, with the constant
	/// that says why without quoting the document.
	fn with_reason(message: Text, reason: &'static str) -> Self {
		Error(Box::new(Inner::Custom {
			message,
			at: None,
			trail: Vec::new(),
			wanted: None,
			reason: Some(reason),
		}))
	}

	/// The entry of `known` that the message of a serde implementation is, word
	/// for word. A caller that owns a set of constant messages prints the one it
	/// recognises and no other, so a message built around a value never shows.
	pub fn custom_among(&self, known: &[&'static str]) -> Option<&'static str> {
		match &*self.0 {
			Inner::Custom { message, .. } => {
				known.iter().copied().find(|text| *text == message.text)
			}
			_ => None,
		}
	}

	/// Add one step to the front of the key path of a serde message, as the
	/// reader unwinds out of the key or index it was in. Other errors are
	/// unchanged.
	pub(crate) fn within(mut self, segment: Segment) -> Self {
		if let Inner::Custom { trail, .. } = self.0.as_mut() {
			trail.insert(0, segment);
		}
		self
	}

	/// A fixed message about the document.
	pub fn value(message: &'static str, mark: Option<Mark>) -> Self {
		Error(Box::new(Inner::Value { message, mark }))
	}

	/// A ceiling that was passed.
	pub fn limit(message: &'static str, mark: Option<Mark>) -> Self {
		Error(Box::new(Inner::Limit { message, mark }))
	}

	/// Give a serde message the position and the key path it happened at. An
	/// error that already has a position, or is of another kind, is unchanged.
	///
	/// The path is built only when it is kept, so an error that already has a
	/// position, or of another kind, costs no string on the way up.
	pub fn at(mut self, mark: Mark, path: impl FnOnce() -> String) -> Self {
		if let Inner::Custom { at, .. } = self.0.as_mut() {
			if at.is_none() {
				*at = Some((mark, bounded(path())));
			}
		}
		self
	}

	/// Give a serde message without a position the place its key path is
	/// written at in `source`, the text the value was read from. `prefix` is
	/// the path of the value inside that text. Only an error with a key path
	/// and no position is looked up, and only when `source` has that path: an
	/// error whose path is not in the text keeps no position, never a wrong one.
	pub fn locate(self, source: &str, prefix: &[Step]) -> Self {
		let found = match &*self.0 {
			Inner::Custom {
				at: None, trail, ..
			} if !trail.is_empty() => {
				let mut steps = prefix.to_vec();
				let mut known = true;
				for segment in trail {
					match segment {
						Segment::Key(key) => steps.push(Step::Key(key.clone())),
						Segment::Index(index) => steps.push(Step::Index(*index)),
						Segment::Unknown => known = false,
					}
				}
				if known {
					crate::locate::find(source, &steps)
						.map(|mark| (mark, bounded(render_trail(trail))))
				} else {
					None
				}
			}
			_ => None,
		};
		let mut this = self;
		if let (Some(found), Inner::Custom { at, .. }) = (found, this.0.as_mut()) {
			*at = Some(found);
		}
		this
	}

	/// The key path the error happened at, such as `services.web.ports[1]`,
	/// when it has one. Keys are the names the file gives, never values.
	pub fn path(&self) -> Option<String> {
		match &*self.0 {
			Inner::Custom {
				at: Some((_, path)),
				..
			} if path != "." => Some(path.clone()),
			Inner::Custom { trail, .. } if !trail.is_empty() => Some(bounded(render_trail(trail))),
			_ => None,
		}
	}

	/// The kind of value the reader expected where it failed, when the
	/// expectation names one.
	pub fn expected(&self) -> Option<Wanted> {
		match &*self.0 {
			Inner::Custom { wanted, .. } => *wanted,
			_ => None,
		}
	}

	/// The broad kind of the error.
	pub fn kind(&self) -> Kind {
		match *self.0 {
			Inner::Character { .. } | Inner::Syntax { .. } => Kind::Syntax,
			Inner::Value { .. } => Kind::Value,
			Inner::Limit { .. } => Kind::Limit,
			Inner::Custom { .. } => Kind::Custom,
		}
	}

	/// Where the error is, when it has a position.
	pub fn location(&self) -> Option<Location> {
		let mark = match &*self.0 {
			Inner::Character { .. } => Some(Mark::default()),
			Inner::Syntax { mark, .. } => Some(*mark),
			Inner::Custom { at, .. } => at.as_ref().map(|(mark, _)| *mark),
			Inner::Value { mark, .. } | Inner::Limit { mark, .. } => *mark,
		};
		mark.map(Location::from)
	}

	/// The fixed reason of a refusal of the text, such as a tab in the
	/// indentation or a byte order mark in the middle. These reasons are
	/// constants, so they never quote the input. A message of serde may quote
	/// it, and has a reason here only when a constant was recorded for it.
	pub fn reason(&self) -> Option<&'static str> {
		match &*self.0 {
			Inner::Character { problem, .. } | Inner::Syntax { problem, .. } => Some(problem),
			Inner::Value { message, .. } | Inner::Limit { message, .. } => Some(message),
			Inner::Custom { reason, .. } => *reason,
		}
	}
}

/// The path of a trail: `a.b[1].c`, the first key without a dot.
/// The most characters of a key path an error prints. A longer path is cut
/// and ends with `...`. Every segment takes at least two characters, so the
/// limit bounds the depth printed as well as the length.
pub const PATH_CHARS_LIMIT: usize = 160;

/// `path` cut to [`PATH_CHARS_LIMIT`] characters, with `...` marking the cut.
fn bounded(path: String) -> String {
	match path.char_indices().nth(PATH_CHARS_LIMIT) {
		None => path,
		Some((cut, _)) => format!("{}...", &path[..cut]),
	}
}

fn render_trail(trail: &[Segment]) -> String {
	let mut out = String::new();
	let mut first = true;
	for segment in trail {
		match segment {
			Segment::Index(index) => out.push_str(&format!("[{index}]")),
			Segment::Key(key) => {
				if !first {
					out.push('.');
				}
				out.push_str(key);
			}
			Segment::Unknown => {
				if !first {
					out.push('.');
				}
				out.push('?');
			}
		}
		first = false;
	}
	out
}

/// ` at line L column C`, or nothing for the first character of the text.
fn write_position(f: &mut fmt::Formatter<'_>, mark: Mark) -> fmt::Result {
	if mark.is_start() {
		Ok(())
	} else {
		write!(f, " at {mark}")
	}
}

impl fmt::Display for Error {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match &*self.0 {
			Inner::Character { problem, offset } => {
				f.write_str(problem)?;
				if *offset != 0 {
					write!(f, " at position {offset}")?;
				}
				Ok(())
			}
			Inner::Syntax {
				problem,
				mark,
				context,
			} => {
				f.write_str(problem)?;
				write_position(f, *mark)?;
				if let Some((context, start)) = context {
					write!(f, ", {context}")?;
					if start.line != mark.line || start.column != mark.column {
						write_position(f, *start)?;
					}
				}
				Ok(())
			}
			Inner::Custom { message, at, .. } => match at {
				Some((mark, path)) => {
					if path != "." {
						write!(f, "{path}: ")?;
					}
					f.write_str(&message.text)?;
					write_position(f, *mark)
				}
				None => f.write_str(&message.text),
			},
			Inner::Value { message, mark } | Inner::Limit { message, mark } => {
				f.write_str(message)?;
				match mark {
					Some(mark) => write_position(f, *mark),
					None => Ok(()),
				}
			}
		}
	}
}

impl std::error::Error for Error {}

/// The messages of a visitor keep serde's wording, which names the value it
/// refused: a reader that needs the kind alone reads [`Error::expected`], and
/// the message is never shown to a user. The expectation is recorded as a kind
/// from a closed set.
impl serde::de::Error for Error {
	fn custom<T: fmt::Display>(message: T) -> Self {
		let message = message.to_string();
		// A mapping read through a visitor can only report a repeated key this
		// way, with the text the tree builder uses.
		if message.starts_with("duplicate entry ") {
			return Error::duplicate(message);
		}
		Error::message(message)
	}

	fn invalid_type(found: Unexpected<'_>, expected: &dyn Expected) -> Self {
		Error::expecting(
			format!("invalid type: {found}, expected {expected}"),
			expected,
		)
	}

	fn invalid_value(found: Unexpected<'_>, expected: &dyn Expected) -> Self {
		Error::expecting(
			format!("invalid value: {found}, expected {expected}"),
			expected,
		)
	}

	fn unknown_variant(variant: &str, expected: &'static [&'static str]) -> Self {
		let message =
			<serde::de::value::Error as serde::de::Error>::unknown_variant(variant, expected);
		Error::with_reason(Text::with_value(message.to_string()), UNKNOWN_WORD)
	}

	fn unknown_field(field: &str, expected: &'static [&'static str]) -> Self {
		let message = <serde::de::value::Error as serde::de::Error>::unknown_field(field, expected);
		Error::with_reason(Text::with_value(message.to_string()), UNKNOWN_KEY)
	}

	fn missing_field(field: &'static str) -> Self {
		Error::with_reason(Text::plain(format!("missing field `{field}`")), MISSING_KEY)
	}

	fn duplicate_field(field: &'static str) -> Self {
		Error::with_reason(
			Text::plain(format!("duplicate field `{field}`")),
			KEY_WRITTEN_TWICE,
		)
	}
}

impl Error {
	/// A serde message about a value of the wrong kind, with the kind it
	/// expected.
	fn expecting(message: String, expected: &dyn Expected) -> Self {
		Error(Box::new(Inner::Custom {
			message: Text::with_value(message),
			at: None,
			trail: Vec::new(),
			wanted: Wanted::classify(&expected.to_string()),
			reason: None,
		}))
	}
}

impl serde::ser::Error for Error {
	fn custom<T: fmt::Display>(message: T) -> Self {
		Error::message(message.to_string())
	}
}

#[cfg(test)]
#[path = "error_tests.rs"]
mod tests;
