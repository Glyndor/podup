//! The written forms of a tag and of a scalar.
//!
//! Adapted from libyaml-rs (`src/emitter.rs`); see `yaml/LICENSE-libyaml`.
//!
//! The line width is unlimited here, so no method folds a line.

use super::writer::Writer;
use crate::reader::is_break;

/// Characters that a tag suffix may hold as they are; every other character
/// is written as percent-encoded bytes.
const TAG_CHARS: &str = "_-;/?:@&=+$,.~*'()[]";

impl Writer {
	/// Write a tag, which is the whole tag and begins with `!`.
	pub fn write_tag(&mut self, tag: &str) {
		if tag == "!" {
			self.write_indicator("!<", true, false, false);
			self.write_tag_content("!");
			self.write_indicator(">", false, false, false);
		} else {
			if !self.whitespace {
				self.put(' ');
			}
			self.put('!');
			self.whitespace = false;
			self.indention = false;
			self.write_tag_content(tag.strip_prefix('!').unwrap_or(tag));
		}
	}

	fn write_tag_content(&mut self, text: &str) {
		for c in text.chars() {
			if c.is_ascii_alphanumeric() || TAG_CHARS.contains(c) {
				self.put(c);
			} else {
				let mut buffer = [0u8; 4];
				for byte in c.encode_utf8(&mut buffer).bytes() {
					for escaped in format!("%{byte:02X}").chars() {
						self.put(escaped);
					}
				}
			}
		}
		self.whitespace = false;
		self.indention = false;
	}

	/// Write a plain scalar. Only text without line breaks is written this way.
	pub fn write_plain(&mut self, value: &str) {
		if !self.whitespace && !value.is_empty() {
			self.put(' ');
		}
		for c in value.chars() {
			self.put(c);
		}
		self.whitespace = false;
		self.indention = false;
	}

	/// Write a single-quoted scalar. A quote is doubled, and a line break in
	/// the text is written as an empty line, the way a folded scalar reads it.
	/// The text must not hold a line break followed by a space: the writer would
	/// put the space before the indent. `emit/mod.rs` picks this style only when
	/// `analyze` allows it, and `analyze` clears it for that text (`break_space`).
	pub fn write_single_quoted(&mut self, value: &str) {
		self.write_indicator("'", true, false, false);
		let mut breaks = false;
		for c in value.chars() {
			if c == ' ' {
				self.put(c);
			} else if is_break(c) {
				if !breaks && c == '\n' {
					self.put_break();
				}
				self.write_break(c);
				self.indention = true;
				breaks = true;
			} else {
				if breaks {
					self.write_indent();
				}
				if c == '\'' {
					self.put('\'');
				}
				self.put(c);
				self.indention = false;
				breaks = false;
			}
		}
		if breaks {
			self.write_indent();
		}
		self.write_indicator("'", false, false, false);
		self.whitespace = false;
		self.indention = false;
	}

	/// Write a double-quoted scalar. Characters that are not written as they
	/// are, line breaks, quotes and backslashes are escaped.
	pub fn write_double_quoted(&mut self, value: &str) {
		self.write_indicator("\"", true, false, false);
		for c in value.chars() {
			if !super::analyze::is_writable(c) || is_break(c) || c == '"' || c == '\\' {
				self.write_escape(c);
			} else {
				self.put(c);
			}
		}
		self.write_indicator("\"", false, false, false);
		self.whitespace = false;
		self.indention = false;
	}

	fn write_escape(&mut self, c: char) {
		self.put('\\');
		let named = match c {
			'\0' => Some('0'),
			'\u{7}' => Some('a'),
			'\u{8}' => Some('b'),
			'\t' => Some('t'),
			'\n' => Some('n'),
			'\u{b}' => Some('v'),
			'\u{c}' => Some('f'),
			'\r' => Some('r'),
			'\u{1b}' => Some('e'),
			'"' => Some('"'),
			'\\' => Some('\\'),
			'\u{85}' => Some('N'),
			'\u{2028}' => Some('L'),
			'\u{2029}' => Some('P'),
			_ => None,
		};
		if let Some(name) = named {
			self.put(name);
			return;
		}
		let code = u32::from(c);
		let escaped = if code <= 0xFF {
			format!("x{code:02X}")
		} else if code <= 0xFFFF {
			format!("u{code:04X}")
		} else {
			format!("U{code:08X}")
		};
		for e in escaped.chars() {
			self.put(e);
		}
	}

	/// Write a block literal. The hints after `|` tell a reader how the text
	/// starts and ends: an indentation hint when it starts with a space or a
	/// break, and a chomping hint for the final line break.
	pub fn write_literal(&mut self, value: &str) {
		self.write_indicator("|", true, false, false);
		if value.starts_with(' ') || value.chars().next().is_some_and(is_break) {
			self.write_indicator("2", false, false, false);
		}
		let mut reversed = value.chars().rev();
		let last = reversed.next();
		let before = reversed.next();
		match (last, before) {
			(Some(last), before) if is_break(last) => match before {
				None => self.write_indicator("+", false, false, false),
				Some(before) if is_break(before) => {
					self.write_indicator("+", false, false, false);
				}
				Some(_) => {}
			},
			_ => self.write_indicator("-", false, false, false),
		}
		self.put_break();
		self.indention = true;
		self.whitespace = true;
		let mut breaks = true;
		for c in value.chars() {
			if is_break(c) {
				self.write_break(c);
				self.indention = true;
				breaks = true;
			} else {
				if breaks {
					self.write_indent();
				}
				self.put(c);
				self.indention = false;
				breaks = false;
			}
		}
	}
}

#[cfg(test)]
#[path = "scalar_tests.rs"]
mod tests;
