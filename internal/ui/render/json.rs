//! Rewriting of the characters a terminal would act on inside rendered JSON.
//! `serde_json` escapes only the characters below U+0020, so DEL, the C1
//! controls and the bidirectional and zero-width characters reach a terminal
//! as they are, and a document that carries them can change what the screen
//! shows.

use std::borrow::Cow;

use super::table::is_terminal_unsafe;

/// Rewrite the characters a terminal would act on in `json` as `\uXXXX`
/// escapes, so the document can be printed without driving the terminal and
/// still decodes to the same value.
///
/// A character is rewritten when it is U+007F, or it is not ASCII and
/// `is_terminal_unsafe` names it, or it is in U+0080..=U+009F. Each UTF-16 unit
/// of the character becomes one escape with exactly four hexadecimal digits, so
/// a character above U+FFFF is written as a surrogate pair, the form JSON reads
/// back (RFC 8259, section 7). A single four-digit escape cannot hold such a
/// character, and a longer one would be read as a short escape followed by
/// text.
///
/// The ASCII controls below U+0020 are not touched. Outside a string a line
/// feed or a tab is layout, and inside a string the serializer has already
/// escaped them. The rewrite is safe because outside a string none of the
/// rewritten characters can occur in a JSON document: its structure is ASCII
/// punctuation and the four whitespace characters, and a string is the only
/// place where a character outside ASCII is allowed. Inside a string the
/// escape decodes to the character it replaces.
///
/// Borrows when nothing needs rewriting.
pub fn escape_json(json: &str) -> Cow<'_, str> {
	if !json.chars().any(needs_escape) {
		return Cow::Borrowed(json);
	}
	let mut out = String::with_capacity(json.len() + 8);
	for c in json.chars() {
		if !needs_escape(c) {
			out.push(c);
			continue;
		}
		let mut units = [0_u16; 2];
		for unit in c.encode_utf16(&mut units).iter() {
			out.push_str(&format!("\\u{unit:04x}"));
		}
	}
	Cow::Owned(out)
}

/// Whether [`escape_json`] rewrites `c`.
fn needs_escape(c: char) -> bool {
	c == '\u{7f}' || ('\u{80}'..='\u{9f}').contains(&c) || (!c.is_ascii() && is_terminal_unsafe(c))
}

#[cfg(test)]
#[path = "json_tests.rs"]
mod tests;
