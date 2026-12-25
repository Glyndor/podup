//! The JSON form of a record. The text fields carry the value the proxy wrote,
//! so a program reads the same value back. The characters a terminal would act
//! on are written as `\uXXXX` escapes instead of raw, so the line is harmless
//! on a screen and still parses to the same value.

use std::io::{self, Write};

use serde::Serialize;
use serde_json::ser::Formatter;

use super::Record;
use crate::error::{ComposeError, Result};
use crate::ui::is_terminal_unsafe;

/// The JSON formatter of a record: the default one, except that a character
/// `is_terminal_unsafe` names is written as a `\uXXXX` escape, a surrogate pair
/// above U+FFFF. The characters JSON requires to be escaped, the quotation mark,
/// the backslash and the controls below U+0020, are escaped by the default.
struct Escaping;

impl Formatter for Escaping {
	fn write_string_fragment<W>(&mut self, writer: &mut W, fragment: &str) -> io::Result<()>
	where
		W: ?Sized + Write,
	{
		let mut start = 0;
		for (at, c) in fragment.char_indices() {
			if !is_terminal_unsafe(c) {
				continue;
			}
			writer.write_all(&fragment.as_bytes()[start..at])?;
			let mut units = [0_u16; 2];
			for unit in c.encode_utf16(&mut units).iter() {
				writer.write_all(format!("\\u{unit:04x}").as_bytes())?;
			}
			start = at + c.len_utf8();
		}
		writer.write_all(&fragment.as_bytes()[start..])
	}
}

/// The record as one line of JSON, without a line feed.
pub(super) fn line(record: &Record) -> Result<String> {
	let mut out = Vec::new();
	let mut serializer = serde_json::Serializer::with_formatter(&mut out, Escaping);
	record
		.serialize(&mut serializer)
		.map_err(|e| ComposeError::Build(format!("invalid egress record: {e}")))?;
	String::from_utf8(out).map_err(|e| ComposeError::Build(format!("invalid egress record: {e}")))
}
