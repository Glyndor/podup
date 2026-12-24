//! One JSON object per line for each decision the proxy takes. The encoder is its own: what a client sends reaches these lines, so every text is escaped and cut to a fixed length.

/// The longest text, in bytes, a line carries for one key.
pub const MAX_TEXT: usize = 253;

/// The version of the line format. Every line starts with it, as `"v"`.
///
/// Adding a key or a new event kind keeps the version: a reader ignores keys it
/// does not know and skips kinds it does not know. Removing a key, changing its
/// type or changing what a value means raises the version. A reader skips and
/// counts the lines of a version it does not know.
pub const FORMAT_VERSION: u64 = 1;

/// The hex digits, from zero to fifteen, in lower case.
const HEX: [char; 16] = [
	'0', '1', '2', '3', '4', '5', '6', '7', '8', '9', 'a', 'b', 'c', 'd', 'e', 'f',
];

/// One line being built.
#[derive(Debug)]
pub struct Line {
	text: String,
}

impl Line {
	/// Starts a line with the format version and the time, in whole seconds
	/// since the Unix epoch.
	pub fn new(unix_secs: u64) -> Line {
		let mut text = String::from("{\"v\":");
		text.push_str(&FORMAT_VERSION.to_string());
		text.push_str(",\"time\":");
		text.push_str(&unix_secs.to_string());
		Line { text }
	}

	/// Adds a text under `key`, escaped and cut to `MAX_TEXT` bytes.
	pub fn text(mut self, key: &'static str, value: &str) -> Line {
		self.text.push_str(",\"");
		self.text.push_str(key);
		self.text.push_str("\":\"");
		escape(cut(value), &mut self.text);
		self.text.push('"');
		self
	}

	/// Adds a whole number under `key`.
	pub fn number(mut self, key: &'static str, value: u64) -> Line {
		self.text.push_str(",\"");
		self.text.push_str(key);
		self.text.push_str("\":");
		self.text.push_str(&value.to_string());
		self
	}

	/// Closes the object and ends the line.
	pub fn finish(mut self) -> String {
		self.text.push('}');
		self.text.push('\n');
		self.text
	}
}

/// The longest prefix of the text that fits in `MAX_TEXT` bytes and ends on a char boundary.
fn cut(text: &str) -> &str {
	if text.len() <= MAX_TEXT {
		return text;
	}
	let mut end = MAX_TEXT;
	while !text.is_char_boundary(end) {
		end -= 1;
	}
	&text[..end]
}

/// Writes the text with the characters that would close the string or the line escaped.
fn escape(text: &str, out: &mut String) {
	for ch in text.chars() {
		match ch {
			'"' => out.push_str("\\\""),
			'\\' => out.push_str("\\\\"),
			'\n' => out.push_str("\\n"),
			'\r' => out.push_str("\\r"),
			'\t' => out.push_str("\\t"),
			'\u{2028}' => out.push_str("\\u2028"),
			'\u{2029}' => out.push_str("\\u2029"),
			_ => {
				let code = ch as u32;
				if code < 0x20 || code == 0x7f {
					out.push_str("\\u00");
					out.push(HEX[((code >> 4) & 0xf) as usize]);
					out.push(HEX[(code & 0xf) as usize]);
				} else {
					out.push(ch);
				}
			}
		}
	}
}

#[cfg(test)]
#[path = "log_tests.rs"]
mod tests;
