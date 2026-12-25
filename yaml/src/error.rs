//! The error of the YAML reader and writer, with the position it names.
//!
//! The message forms are those of `yaml_serde` (`src/error.rs` and
//! `src/libyaml/error.rs`); see `yaml/LICENSE-libyaml`.

use std::fmt;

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
	Custom {
		message: String,
		at: Option<(Mark, String)>,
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
		Error(Box::new(Inner::Custom { message, at: None }))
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
	pub fn at(mut self, mark: Mark, path: &str) -> Self {
		if let Inner::Custom { at, .. } = self.0.as_mut() {
			if at.is_none() {
				*at = Some((mark, path.to_string()));
			}
		}
		self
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
			Inner::Custom { message, at } => match at {
				Some((mark, path)) => {
					if path != "." {
						write!(f, "{path}: ")?;
					}
					f.write_str(message)?;
					write_position(f, *mark)
				}
				None => f.write_str(message),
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

impl serde::de::Error for Error {
	fn custom<T: fmt::Display>(message: T) -> Self {
		Error::message(message.to_string())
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
