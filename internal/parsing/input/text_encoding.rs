//! The text podup reads from a file it was given, and why bytes are refused.
//!
//! Windows PowerShell 5.1 writes `>` output as UTF-16 with a byte order mark,
//! so a compose document can arrive that way. A compose document is decoded
//! from either UTF-16 order. An env file is only read as UTF-8: a UTF-16 env
//! file is refused and the message says how to save it again.

use std::fmt;

/// Why the bytes of a file are not text podup reads. The message names no path
/// and no content: the caller puts the file name in front of it.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum TextProblem {
	/// An env file that starts with a UTF-16 byte order mark.
	Utf16Env,
	/// A UTF-16 document that is broken; the reason says how.
	BrokenUtf16(&'static str),
	/// Bytes that are not valid UTF-8. `line` is the line of the first bad byte.
	NotUtf8 { line: usize },
}

impl fmt::Display for TextProblem {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			Self::Utf16Env => write!(f, "the file is UTF-16; save it as UTF-8"),
			Self::BrokenUtf16(reason) => {
				write!(
					f,
					"the file is not valid UTF-16 ({reason}); save it as UTF-8"
				)
			}
			Self::NotUtf8 { line } => {
				write!(
					f,
					"the file is not valid UTF-8 at line {line}; save it as UTF-8"
				)
			}
		}
	}
}

/// Decode a compose document. A file that starts with a UTF-16 byte order mark
/// (`FF FE` little endian, `FE FF` big endian) is decoded and the mark is not
/// part of the text. Any other file must be UTF-8, with or without a mark.
pub(crate) fn decode_document(bytes: Vec<u8>) -> Result<String, TextProblem> {
	match bytes.get(..2) {
		Some(&[0xFF, 0xFE]) => decode_utf16(&bytes[2..], false),
		Some(&[0xFE, 0xFF]) => decode_utf16(&bytes[2..], true),
		_ => decode_utf8(bytes),
	}
}

/// Decode an env file. Only UTF-8 is read; a UTF-16 mark is refused rather than
/// decoded, so the file is saved again instead of guessed at.
pub(crate) fn decode_env(bytes: Vec<u8>) -> Result<String, TextProblem> {
	if matches!(bytes.get(..2), Some(&[0xFF, 0xFE]) | Some(&[0xFE, 0xFF])) {
		return Err(TextProblem::Utf16Env);
	}
	decode_utf8(bytes)
}

fn decode_utf8(bytes: Vec<u8>) -> Result<String, TextProblem> {
	String::from_utf8(bytes).map_err(|e| {
		let valid = e.utf8_error().valid_up_to();
		let line = 1 + e.as_bytes()[..valid]
			.iter()
			.filter(|b| **b == b'\n')
			.count();
		TextProblem::NotUtf8 { line }
	})
}

fn decode_utf16(body: &[u8], big_endian: bool) -> Result<String, TextProblem> {
	if !body.len().is_multiple_of(2) {
		return Err(TextProblem::BrokenUtf16("an odd number of bytes"));
	}
	let (pairs, _) = body.as_chunks::<2>();
	let units = pairs.iter().map(|pair| {
		if big_endian {
			u16::from_be_bytes(*pair)
		} else {
			u16::from_le_bytes(*pair)
		}
	});
	char::decode_utf16(units)
		.collect::<std::result::Result<String, _>>()
		.map_err(|_| TextProblem::BrokenUtf16("a surrogate without its pair"))
}

#[cfg(test)]
#[path = "text_encoding_tests.rs"]
mod tests;
