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

	/// The column after a byte order mark stepped over at column zero.
	fn column_after_byte_order_mark(column: usize) -> usize;

	/// What a byte order mark at column zero means when it is not the first
	/// character of the stream.
	fn byte_order_mark_after_start(at: Mark) -> Result<(), Error>;
}

pub(crate) struct Shipped;

impl Policy for Shipped {
	/// One character, or one CR LF pair, so the first refused character of the
	/// text is reported at its own line and column.
	fn check_characters(rest: &str, at: Mark) -> Result<(Mark, usize), Error> {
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
	fn column_after_byte_order_mark(column: usize) -> usize {
		column
	}

	fn byte_order_mark_after_start(at: Mark) -> Result<(), Error> {
		Err(Error::syntax(BYTE_ORDER_MARK_AFTER_START, at, None))
	}
}
