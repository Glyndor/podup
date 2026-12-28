//! The characters of a document: which are allowed, where each one is, and how
//! a line break is stepped over.
//!
//! The rules are libyaml's (`reader.c` and the cursor of `scanner.c`); see
//! `yaml/LICENSE-libyaml`.

use crate::error::{Error, Mark};
use crate::policy::{Policy, Shipped};

/// Whether the reader accepts `c` anywhere in a document, comments included.
pub fn is_printable(c: char) -> bool {
	matches!(
		c,
		'\t' | '\n'
			| '\r' | ' '..='~'
			| '\u{85}'
			| '\u{a0}'..='\u{d7ff}'
			| '\u{e000}'..='\u{fffd}'
			| '\u{10000}'..='\u{10ffff}'
	)
}

/// Whether `c` ends a line. YAML 1.1 counts NEL, LS and PS besides CR and LF.
pub fn is_break(c: char) -> bool {
	matches!(c, '\r' | '\n' | '\u{85}' | '\u{2028}' | '\u{2029}')
}

/// Move `mark` over the first character of `rest`, or over a CR LF pair, and
/// return how many characters that was: 0 when `rest` is empty.
pub fn step(mark: &mut Mark, rest: &str) -> usize {
	let (bytes, characters, breaks) = if rest.starts_with("\r\n") {
		(2, 2, true)
	} else if let Some(c) = rest.chars().next() {
		(c.len_utf8(), 1, is_break(c))
	} else {
		return 0;
	};
	mark.index = mark.index.saturating_add(bytes);
	if breaks {
		mark.line = mark.line.saturating_add(1);
		mark.column = 0;
	} else {
		mark.column = mark.column.saturating_add(1);
	}
	characters
}

type Check = fn(&str, Mark) -> Result<(Mark, usize), Error>;

/// A cursor over a document that validates characters as they are needed.
///
/// Call [`Reader::require`] before looking ahead or stepping: only validated
/// characters may be consumed. The read cursor never passes the validated end,
/// and a CR LF pair is validated whole: a CR is never validated while the LF
/// after it is not, so one line break is one break whenever it is read.
#[derive(Clone, Debug)]
pub struct Reader<'a> {
	input: &'a str,
	mark: Mark,
	checked: Mark,
	unread: usize,
	check: Check,
	bom: fn(Mark) -> Result<usize, Error>,
}

impl<'a> Reader<'a> {
	/// A reader at the start of `input`.
	pub fn new(input: &'a str) -> Self {
		Reader::with_policy::<Shipped>(input)
	}

	pub(crate) fn with_policy<P: Policy>(input: &'a str) -> Self {
		Reader {
			input,
			mark: Mark::default(),
			checked: Mark::default(),
			unread: 0,
			check: P::check_characters,
			bom: P::byte_order_mark,
		}
	}

	/// The position of the next character.
	#[inline]
	pub fn mark(&self) -> Mark {
		self.mark
	}

	/// Validate until `count` characters are ready or the input ends. A CR LF
	/// pair is validated whole, and its line break is counted once: the LF
	/// after a validated CR adds no line, whichever check reads the CR.
	#[inline]
	pub fn require(&mut self, count: usize) -> Result<(), Error> {
		if self.unread >= count && !self.cr_awaits_lf() {
			return Ok(());
		}
		self.require_more(count)
	}

	fn require_more(&mut self, count: usize) -> Result<(), Error> {
		loop {
			if self.cr_awaits_lf() {
				self.checked.index = self.checked.index.saturating_add(1);
				self.unread = self.unread.saturating_add(1);
				continue;
			}
			if self.unread >= count {
				break;
			}
			let rest = self.input.get(self.checked.index..).unwrap_or_default();
			if rest.is_empty() {
				break;
			}
			let (end, characters) = (self.check)(rest, self.checked)?;
			self.checked = end;
			self.unread = self.unread.saturating_add(characters);
		}
		Ok(())
	}

	/// Whether the validated input ends in a CR whose LF is not validated yet.
	/// Both checks read one byte: CR and LF never occur inside a longer
	/// character, so the byte at the cursor is the character there.
	#[inline]
	fn cr_awaits_lf(&self) -> bool {
		let bytes = self.input.as_bytes();
		let validated_ends_in_cr = self
			.checked
			.index
			.checked_sub(1)
			.and_then(|before| bytes.get(before))
			== Some(&b'\r');
		let next_is_lf = bytes.get(self.checked.index) == Some(&b'\n');
		validated_ends_in_cr && next_is_lf
	}

	/// The validated input from the next character on.
	#[inline]
	pub fn rest(&self) -> &'a str {
		self.input
			.get(self.mark.index..self.checked.index)
			.unwrap_or_default()
	}

	/// The character `ahead` places after the next one, if `require` has
	/// validated it. `None` otherwise, past the end included: a caller that
	/// wants more calls `require` first, which reports a refusal.
	#[inline]
	pub fn peek(&self, ahead: usize) -> Option<char> {
		if ahead >= self.unread {
			return None;
		}
		let rest = self.rest();
		match rest.as_bytes().get(..=ahead) {
			// When the first `ahead + 1` bytes are ASCII, the byte at `ahead` is
			// the character there, and no decoding is needed.
			Some(head) if head.is_ascii() => head.last().map(|&byte| char::from(byte)),
			_ => rest.chars().nth(ahead),
		}
	}

	/// Consume the next validated character. A line break is consumed as
	/// [`Reader::skip_line`] consumes it, so the mark is right whichever of the
	/// two the caller used; any other character moves one column on. With no
	/// validated character ahead, or at the end of the input, nothing happens.
	pub fn skip(&mut self) {
		let plain = self.unread > 0
			&& self
				.rest()
				.as_bytes()
				.first()
				.is_some_and(|&byte| byte.is_ascii() && !is_break(char::from(byte)));
		if plain {
			self.advance(1, 1);
			return;
		}
		if let Some(c) = self.peek(0) {
			self.skip_peeked(c);
		}
	}

	/// Consume the next `length` characters, which the caller has taken from the
	/// validated input as an ASCII run. Nothing moves unless those bytes are all
	/// ASCII and none of them is a break.
	pub(crate) fn skip_run(&mut self, length: usize) {
		let plain = self.rest().as_bytes().get(..length).is_some_and(|run| {
			run.iter()
				.all(|&byte| byte.is_ascii() && !is_break(char::from(byte)))
		});
		if plain {
			self.advance(length, length);
		}
	}

	/// Consume the next character, which the caller has read as `c` with
	/// `peek(0)`, so that it is not decoded again. A line break is consumed as
	/// [`Reader::skip_line`] consumes it.
	pub(crate) fn skip_peeked(&mut self, c: char) {
		if is_break(c) {
			let rest = self.rest();
			let characters = step(&mut self.mark, rest);
			self.unread = self.unread.saturating_sub(characters);
		} else {
			self.advance(c.len_utf8(), 1);
		}
	}

	/// Move the cursor over `bytes` bytes that hold `characters` characters, none
	/// of them a break. The caller has validated them.
	fn advance(&mut self, bytes: usize, characters: usize) {
		self.mark.index = self.mark.index.saturating_add(bytes);
		self.mark.column = self.mark.column.saturating_add(characters);
		self.unread = self.unread.saturating_sub(characters);
	}

	/// Consume one line break, a CR LF pair being one. Anything else stays.
	pub fn skip_line(&mut self) {
		if self.peek(0).is_some_and(is_break) {
			let rest = self.rest();
			let characters = step(&mut self.mark, rest);
			self.unread = self.unread.saturating_sub(characters);
		}
	}

	/// Step over a byte order mark that starts a line of the input. Only a
	/// validated mark at column zero is considered. At the start of the stream
	/// it is an encoding signature and is stepped over; later the policy decides,
	/// and the shipped one refuses it, leaving the reader where it is. Anything
	/// else leaves the reader where it is. A mark right after another mark is
	/// judged the same way, so a second one at the start is refused too.
	pub fn skip_byte_order_mark(&mut self) -> Result<(), Error> {
		loop {
			self.require(1)?;
			if self.mark.column != 0 || self.peek(0) != Some('\u{feff}') {
				return Ok(());
			}
			// The validated cursor counted the mark as one column of its line. When
			// it is still on that line, correct it to the policy's count; a cursor
			// past a line break is on another line and keeps its column.
			let on_mark_line = self.checked.line == self.mark.line;
			let column = (self.bom)(self.mark)?;
			self.skip();
			self.mark.column = column;
			if on_mark_line {
				self.checked.column = self.checked.column.saturating_sub(1).saturating_add(column);
			}
		}
	}

	/// Close the last line when the input stops in the middle of it, so that the
	/// mark is at the start of the next line. The index does not change.
	pub fn finish_last_line(&mut self) {
		if self.mark.column != 0 {
			self.mark.column = 0;
			self.mark.line = self.mark.line.saturating_add(1);
		}
	}
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod bom_tests;
