//! The anchors, the aliases and the tags of the scanner: `&name`, `*name`, and
//! the tags `!`, `!!`, `!handle!` and `!<uri>`, with their `%XX` escapes. Follows
//! libyaml's `scanner.c`; see `yaml/LICENSE-libyaml`.

use super::{is_blankz, is_word, Scanner, Token, TokenKind};
use crate::error::{Error, Mark, ALIAS_LIMIT_EXCEEDED};

const ANCHOR_CONTEXT: &str = "while scanning an anchor";
const ALIAS_CONTEXT: &str = "while scanning an alias";
const TAG_CONTEXT: &str = "while scanning a tag";
const TAG_DIRECTIVE_CONTEXT: &str = "while scanning a tag directive";
const PARSING_TAG_CONTEXT: &str = "while parsing a tag";
const PARSING_TAG_DIRECTIVE_CONTEXT: &str = "while parsing a tag directive";
const PARSING_DIRECTIVE_CONTEXT: &str = "while parsing a %TAG directive";
const NAME_PROBLEM: &str = "did not find expected alphabetic or numeric character";
const TAG_URI_PROBLEM: &str = "did not find expected tag URI";
const ESCAPE_PROBLEM: &str = "did not find URI escaped octet";

/// Whether `c` may follow an anchor or an alias name. The indicators of a
/// collection and the characters that begin a directive or a comment are
/// listed, since a name ends before them.
fn ends_name(c: Option<char>) -> bool {
	is_blankz(c) || matches!(c, Some('?' | ':' | ',' | ']' | '}' | '%' | '@' | '`'))
}

/// Whether `c` belongs to a tag URI. Brackets and commas are allowed only in
/// a verbatim tag, `!<...>`, where they are not indicators.
fn is_uri_char(c: Option<char>, verbatim: bool) -> bool {
	match c {
		Some(';' | '/' | '?' | ':' | '@' | '&' | '=' | '+' | '$' | '.' | '%' | '!' | '~') => true,
		Some('*' | '\'' | '(' | ')') => true,
		Some(',' | '[' | ']') => verbatim,
		other => is_word(other),
	}
}

impl Scanner<'_> {
	/// The alias or anchor at the next character. A simple key may begin here,
	/// and no key may begin right after it. Every alias counts against the
	/// alias ceiling of the stream: the counter is not reset by a document
	/// marker.
	pub(crate) fn fetch_anchor(&mut self, alias: bool) -> Result<(), Error> {
		self.save_simple_key()?;
		self.simple_key_allowed = false;
		let token = self.scan_anchor(alias)?;
		if alias {
			self.aliases = self.aliases.saturating_add(1);
			if self.limits.aliases.is_some_and(|max| self.aliases > max) {
				return Err(Error::limit(ALIAS_LIMIT_EXCEEDED, Some(token.start)));
			}
		}
		self.tokens.push_back(token);
		Ok(())
	}

	/// The tag at the next character. A simple key may begin here, and no key
	/// may begin right after it.
	pub(crate) fn fetch_tag(&mut self) -> Result<(), Error> {
		self.save_simple_key()?;
		self.simple_key_allowed = false;
		let token = self.scan_tag()?;
		self.tokens.push_back(token);
		Ok(())
	}

	/// Read `&name` or `*name` as a token. The name is one or more word
	/// characters, and it must end at a blank, a break, the end of the input or
	/// one of the indicators of `ends_name`.
	fn scan_anchor(&mut self, alias: bool) -> Result<Token, Error> {
		let start = self.mark();
		let context = if alias { ALIAS_CONTEXT } else { ANCHOR_CONTEXT };
		self.skip();
		self.require(1)?;
		let mut name = String::new();
		while is_word(self.peek(0)) {
			self.read(&mut name);
			self.require(1)?;
		}
		if name.is_empty() || !ends_name(self.peek(0)) {
			return Err(self.scan_error(context, start, NAME_PROBLEM));
		}
		let end = self.mark();
		let kind = if alias {
			TokenKind::Alias { name }
		} else {
			TokenKind::Anchor { name }
		};
		Ok(Token::new(kind, start, end))
	}

	/// Read a tag as a token, in one of the forms `!<uri>`, `!!suffix`,
	/// `!handle!suffix` and `!suffix`. A tag must end at a blank or a break, or at
	/// a `,` inside a flow collection.
	fn scan_tag(&mut self) -> Result<Token, Error> {
		let start = self.mark();
		self.require(2)?;
		let (handle, mut suffix) = if self.peek(1) == Some('<') {
			self.skip();
			self.skip();
			let suffix = self.scan_tag_uri(true, false, "", start)?;
			if self.peek(0) != Some('>') {
				return Err(self.scan_error(TAG_CONTEXT, start, "did not find the expected '>'"));
			}
			self.skip();
			(String::new(), suffix)
		} else {
			self.scan_tag_shorthand(start)?
		};
		self.require(1)?;
		let comma_in_flow = self.flow_level != 0 && self.peek(0) == Some(',');
		if !is_blankz(self.peek(0)) && !comma_in_flow {
			let problem = "did not find expected whitespace or line break";
			return Err(self.scan_error(TAG_CONTEXT, start, problem));
		}
		// The bytes are NUL terminated in libyaml: an escaped NUL ends the tag.
		if let Some(nul) = suffix.iter().position(|&byte| byte == 0) {
			suffix.truncate(nul);
		}
		let end = self.mark();
		Ok(Token::new(TokenKind::Tag { handle, suffix }, start, end))
	}

	/// The handle and the suffix of a tag that starts with `!` and is not
	/// verbatim. A handle of two or more characters that ends in `!` is a named
	/// handle; otherwise the whole tag is read as a suffix of the primary handle
	/// `!`, and the lone `!` and an empty suffix are the non-specific tag.
	fn scan_tag_shorthand(&mut self, start: Mark) -> Result<(String, Vec<u8>), Error> {
		let handle = self.scan_tag_handle(false, start)?;
		if handle.len() >= 2 && handle.ends_with('!') {
			let suffix = self.scan_tag_uri(false, false, "", start)?;
			return Ok((handle, suffix));
		}
		let suffix = self.scan_tag_uri(false, false, &handle, start)?;
		if suffix.first() == Some(&0) || suffix.is_empty() {
			return Ok((String::new(), b"!".to_vec()));
		}
		Ok(("!".to_owned(), suffix))
	}

	/// Read a tag handle: `!`, `!!`, or `!word!`. In a `%TAG` directive a handle
	/// that does not end in `!` must be exactly `!`.
	pub(crate) fn scan_tag_handle(
		&mut self,
		directive: bool,
		start: Mark,
	) -> Result<String, Error> {
		self.require(1)?;
		if self.peek(0) != Some('!') {
			let context = if directive {
				TAG_DIRECTIVE_CONTEXT
			} else {
				TAG_CONTEXT
			};
			return Err(self.scan_error(context, start, "did not find expected '!'"));
		}
		let mut handle = String::new();
		self.read(&mut handle);
		self.require(1)?;
		while is_word(self.peek(0)) {
			self.read(&mut handle);
			self.require(1)?;
		}
		if self.peek(0) == Some('!') {
			self.read(&mut handle);
		} else if directive && handle != "!" {
			return Err(self.scan_error(
				PARSING_TAG_DIRECTIVE_CONTEXT,
				start,
				"did not find expected '!'",
			));
		}
		Ok(handle)
	}

	/// Read the URI of a tag, or of a `%TAG` directive when `directive` is set.
	/// `head` is the part of the tag already read, and its first byte is not
	/// part of the URI: the output starts with the rest of `head`. The URI is
	/// returned as bytes, because `%XX` escapes may spell bytes that are not
	/// UTF-8. At least one character must be read, `head` included.
	pub(crate) fn scan_tag_uri(
		&mut self,
		verbatim: bool,
		directive: bool,
		head: &str,
		start: Mark,
	) -> Result<Vec<u8>, Error> {
		let mut length = head.len();
		let mut out = head.as_bytes().get(1..).unwrap_or_default().to_vec();
		self.require(1)?;
		while is_uri_char(self.peek(0), verbatim) {
			if self.peek(0) == Some('%') {
				self.scan_uri_escapes(directive, start, &mut out)?;
			} else {
				self.read_utf8(&mut out);
			}
			length = length.saturating_add(1);
			self.require(1)?;
		}
		if length == 0 {
			let context = if directive {
				PARSING_DIRECTIVE_CONTEXT
			} else {
				PARSING_TAG_CONTEXT
			};
			return Err(self.scan_error(context, start, TAG_URI_PROBLEM));
		}
		Ok(out)
	}

	/// Consume the character at the reader and append its UTF-8 bytes to `out`.
	fn read_utf8(&mut self, out: &mut Vec<u8>) {
		if let Some(c) = self.peek(0) {
			let mut encoded = [0_u8; 4];
			out.extend_from_slice(c.encode_utf8(&mut encoded).as_bytes());
			self.skip();
		}
	}

	/// Read the `%XX` escapes that make one UTF-8 character, and append their
	/// octets to `out`. The lead octet gives the width, and each following octet
	/// must be a continuation octet. The value is not decoded: overlong forms and
	/// surrogates pass, as they did before.
	fn scan_uri_escapes(
		&mut self,
		directive: bool,
		start: Mark,
		out: &mut Vec<u8>,
	) -> Result<(), Error> {
		let context = if directive {
			PARSING_DIRECTIVE_CONTEXT
		} else {
			PARSING_TAG_CONTEXT
		};
		let mut width = 0_usize;
		let mut read = 0_usize;
		loop {
			self.require(3)?;
			let Some(octet) = self.escaped_octet() else {
				return Err(self.scan_error(context, start, ESCAPE_PROBLEM));
			};
			if read == 0 {
				width = match octet {
					0x00..=0x7F => 1,
					0xC0..=0xDF => 2,
					0xE0..=0xEF => 3,
					0xF0..=0xF7 => 4,
					_ => {
						let problem = "found an incorrect leading UTF-8 octet";
						return Err(self.scan_error(context, start, problem));
					}
				};
			} else if octet & 0xC0 != 0x80 {
				let problem = "found an incorrect trailing UTF-8 octet";
				return Err(self.scan_error(context, start, problem));
			}
			out.push(octet);
			self.skip();
			self.skip();
			self.skip();
			read = read.saturating_add(1);
			if read == width {
				return Ok(());
			}
		}
	}

	/// The octet spelled by a `%` and two hex digits at the reader, if they are
	/// there. The caller has validated three characters.
	fn escaped_octet(&self) -> Option<u8> {
		if self.peek(0) != Some('%') {
			return None;
		}
		let high = self.peek(1)?.to_digit(16)?;
		let low = self.peek(2)?.to_digit(16)?;
		let value = high.checked_mul(16)?.checked_add(low)?;
		u8::try_from(value).ok()
	}
}

#[cfg(test)]
#[path = "tags_tests.rs"]
mod tests;
