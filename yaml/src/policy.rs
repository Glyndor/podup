//! The points where the reader's behaviour is chosen at compile time. Code that
//! ships always uses [`Shipped`]; a test build can put another implementation
//! next to it.

use crate::error::{Error, Mark, BYTE_ORDER_MARK_AFTER_START, CONTROL_CHARACTERS};
use crate::reader::{is_printable, step};
use crate::resolve::{digits_with_leading_zero, in_widths, Integer};

pub(crate) trait Policy {
	/// Validate from `at`, where `rest` is the input from there. Returns where
	/// the validated part now ends and how many characters were added to it.
	fn check_characters(rest: &str, at: Mark) -> Result<(Mark, usize), Error>;

	/// The integer a plain or `!!int` scalar spells.
	fn integer(text: &str) -> Option<Integer>;

	/// The column after a byte order mark that starts a line at `at`, or the
	/// refusal of one that is not the first character of the stream.
	fn byte_order_mark(at: Mark) -> Result<usize, Error>;

	/// The id of a newly defined anchor. `names` counts the distinct names
	/// defined so far in the document, `definitions` the ids handed out.
	fn anchor_id(names: usize, definitions: usize) -> usize;
}

pub(crate) struct Shipped;

impl Policy for Shipped {
	/// A run of tabs and printable ASCII is validated whole: each of its bytes is
	/// one character of one column, and none is a break. Any other character is
	/// validated alone, one character or one CR LF pair, so the first refused
	/// character of the text is reported at its own line and column.
	fn check_characters(rest: &str, at: Mark) -> Result<(Mark, usize), Error> {
		let run = rest
			.as_bytes()
			.iter()
			.take_while(|&&b| b == b'\t' || (b' '..=b'~').contains(&b))
			.count();
		if run > 0 {
			let mut end = at;
			end.index = end.index.saturating_add(run);
			end.column = end.column.saturating_add(run);
			return Ok((end, run));
		}
		if rest.chars().next().is_some_and(|c| !is_printable(c)) {
			return Err(Error::syntax(CONTROL_CHARACTERS, at, None));
		}
		let mut end = at;
		let characters = step(&mut end, rest);
		Ok((end, characters))
	}

	/// The YAML 1.2 core schema: decimal with an optional sign, and unsigned
	/// `0x` and `0o`.
	fn integer(text: &str) -> Option<Integer> {
		for (prefix, radix) in [("0x", 16), ("0o", 8)] {
			if let Some(digits) = text.strip_prefix(prefix) {
				if !digits.chars().all(|c| c.is_digit(radix)) {
					return None;
				}
				return in_widths(digits, radix);
			}
		}
		if digits_with_leading_zero(text) {
			return None;
		}
		in_widths(text, 10)
	}

	/// A byte order mark takes no column of its own.
	fn byte_order_mark(at: Mark) -> Result<usize, Error> {
		if at.index != 0 {
			return Err(Error::syntax(BYTE_ORDER_MARK_AFTER_START, at, None));
		}
		Ok(at.column)
	}

	/// Every definition has its own id.
	fn anchor_id(_names: usize, definitions: usize) -> usize {
		definitions
	}
}
