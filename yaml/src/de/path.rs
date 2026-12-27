//! The place of a value inside a document, as the messages of the reader name
//! it: `a.b[0]`, with `?` for a key that cannot be named and no text for the
//! root's own prefix.

use std::fmt;

/// Where a value is. It grows only with collections and aliases entered, both
/// bounded by the depth ceiling, so printing it recurses a bounded number of times.
#[derive(Clone, Copy, Debug)]
pub enum Path<'a> {
	/// The document itself.
	Root,
	/// An item of a sequence.
	Seq { parent: &'a Path<'a>, index: usize },
	/// A value under a mapping key.
	Map { parent: &'a Path<'a>, key: &'a str },
	/// A value reached through an alias.
	Alias { parent: &'a Path<'a> },
	/// A value under a key that cannot be written as text.
	Unknown { parent: &'a Path<'a> },
}

impl fmt::Display for Path<'_> {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			Path::Root => f.write_str("."),
			Path::Seq { parent, index } => write!(f, "{parent}[{index}]"),
			Path::Map { parent, key } => {
				write_prefix(f, parent)?;
				f.write_str(key)
			}
			Path::Alias { parent } => write!(f, "{parent}"),
			Path::Unknown { parent } => {
				write_prefix(f, parent)?;
				f.write_str("?")
			}
		}
	}
}

/// The separator a key or an unknown key takes after its parent: nothing under
/// the root, a dot otherwise.
fn write_prefix(f: &mut fmt::Formatter<'_>, parent: &Path<'_>) -> fmt::Result {
	match parent {
		Path::Root => Ok(()),
		other => write!(f, "{other}."),
	}
}

#[cfg(test)]
#[path = "path_tests.rs"]
mod tests;
