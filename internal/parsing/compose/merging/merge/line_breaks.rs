//! U+0085, U+2028 and U+2029 are line breaks to the YAML reader (a YAML 1.1
//! rule), so text after one inside a comment is read as new lines of the file.
//! They are accepted inside quoted scalars only.
//!
//! No scanner is written here: the reader itself says where each character
//! is. A probe copy of the document replaces occurrence `i` with a text that
//! a double-quoted scalar, a single-quoted scalar and everything else read in
//! three different ways. An occurrence is inside quotes when its text comes
//! back from the parsed probe in one of the two quoted readings.

use std::collections::HashSet;
use std::fmt::Write as _;

use serde_yaml::Value;

use super::guards::guard_flow_depth;
use crate::error::{ComposeError, Result};

/// One of the three characters, with its name and its YAML escape.
#[derive(Clone, Copy)]
struct Break {
	character: char,
	name: &'static str,
	escape: &'static str,
}

const BREAKS: [Break; 3] = [
	Break {
		character: '\u{85}',
		name: "U+0085",
		escape: "\\N",
	},
	Break {
		character: '\u{2028}',
		name: "U+2028",
		escape: "\\L",
	},
	Break {
		character: '\u{2029}',
		name: "U+2029",
		escape: "\\P",
	},
];

/// Refuse `content` when one of the three characters is outside a quoted
/// scalar. `content` must be a document the reader already accepts.
pub(super) fn guard_line_breaks(content: &str) -> Result<()> {
	let found: Vec<(usize, Break)> = content
		.char_indices()
		.filter_map(|(at, c)| {
			let known = BREAKS.iter().find(|b| b.character == c);
			known.map(|b| (at, *b))
		})
		.collect();
	let Some(&(first, _)) = found.first() else {
		return Ok(());
	};
	let Some((open, close)) = unused_markers(content) else {
		return Err(refuse_unlocated(content, first));
	};

	let mut probe = String::with_capacity(content.len() + found.len() * 16);
	let mut copied = 0;
	for (index, &(at, broken)) in found.iter().enumerate() {
		probe.push_str(&content[copied..at]);
		// The leading space keeps a backslash before the character a valid
		// escape inside double quotes.
		let _ = write!(probe, " {open}\\x41''{index}{close}");
		copied = at + broken.character.len_utf8();
	}
	probe.push_str(&content[copied..]);

	let Some(tree) = read_probe(&probe) else {
		return Err(refuse_unlocated(content, first));
	};
	let mut quoted = vec![false; found.len()];
	mark_quoted(&tree, open, close, &mut quoted);
	match quoted.iter().position(|inside| !inside) {
		None => Ok(()),
		Some(index) => {
			let (at, broken) = found[index];
			Err(refuse_at(content, at, broken))
		}
	}
}

/// Two private-use characters that no string of the document can hold, written
/// as they are or as a `\u` or `\U` escape.
fn unused_markers(content: &str) -> Option<(char, char)> {
	let mut taken: HashSet<char> = content.chars().collect();
	for (prefix, digits) in [("\\u", 4), ("\\U", 8)] {
		for (at, _) in content.match_indices(prefix) {
			let escaped = content
				.get(at + 2..at + 2 + digits)
				.and_then(|hex| u32::from_str_radix(hex, 16).ok())
				.and_then(char::from_u32);
			taken.extend(escaped);
		}
	}
	let mut free = ('\u{E000}'..='\u{F8FF}').filter(|c| !taken.contains(c));
	Some((free.next()?, free.next()?))
}

/// Parse the probe under the same bounds as the document.
fn read_probe(probe: &str) -> Option<Value> {
	guard_flow_depth(probe).ok()?;
	if probe.contains('*') {
		super::super::alias_budget::within_limit(
			probe,
			super::super::alias_budget::MAX_EXPANDED_NODES,
		)
		.ok()?;
	}
	serde_yaml::from_str(probe).ok()
}

/// Set `quoted[i]` for every probe that was read as quoted text.
fn mark_quoted(value: &Value, open: char, close: char, quoted: &mut [bool]) {
	match value {
		Value::String(text) => {
			for piece in text.split(open).skip(1) {
				let Some((body, _)) = piece.split_once(close) else {
					continue;
				};
				// Double quoted reads `\x41` as `A`; single quoted reads `''`
				// as `'`. Anything else keeps both and matches neither.
				let index = body
					.strip_prefix("A''")
					.or_else(|| body.strip_prefix("\\x41'"))
					.and_then(|digits| digits.parse::<usize>().ok());
				if let Some(slot) = index.and_then(|i| quoted.get_mut(i)) {
					*slot = true;
				}
			}
		}
		Value::Sequence(items) => {
			for item in items {
				mark_quoted(item, open, close, quoted);
			}
		}
		Value::Mapping(map) => {
			for (key, item) in map {
				mark_quoted(key, open, close, quoted);
				mark_quoted(item, open, close, quoted);
			}
		}
		Value::Tagged(tagged) => mark_quoted(&tagged.value, open, close, quoted),
		_ => {}
	}
}

/// Line and column of byte offset `at`, both from 1. Only CR and LF end a line
/// here, which is what an editor shows.
fn line_column(content: &str, at: usize) -> (usize, usize) {
	let before = content[..at].replace("\r\n", "\n").replace('\r', "\n");
	let line = before.matches('\n').count() + 1;
	let column = before.rsplit('\n').next().map_or(0, |l| l.chars().count()) + 1;
	(line, column)
}

/// The error for a character known to be outside quotes. No file content.
fn refuse_at(content: &str, at: usize, broken: Break) -> ComposeError {
	let (line, column) = line_column(content, at);
	let Break { name, escape, .. } = broken;
	ComposeError::Unsupported(format!(
		"compose document has {name} outside a quoted string at line {line}, column {column}; \
		 YAML reads it as a line break. Delete it, or put the whole value in double quotes and \
		 write it as {escape}"
	))
}

/// The error when the probe does not parse, so the loader cannot say whether
/// each character is quoted. This also refuses a double-quoted value that uses
/// one of the characters as a line continuation and is then converted to a
/// typed value (`!!bool "tr\<NEL>ue"`): the probe cannot convert, although the
/// original document loads. Writing the character as an escape, or removing the
/// continuation, is the way out. No file content.
fn refuse_unlocated(content: &str, first: usize) -> ComposeError {
	let (line, column) = line_column(content, first);
	ComposeError::Unsupported(format!(
		"compose document has U+0085, U+2028 or U+2029 at line {line}, column {column} (the first \
		 of them) and the loader could not confirm that each one is inside a quoted string. Delete \
		 it, or write the character as \\N, \\L or \\P inside a double-quoted string where it is \
		 data, not a line continuation"
	))
}

#[cfg(test)]
#[path = "line_breaks_tests.rs"]
mod tests;
