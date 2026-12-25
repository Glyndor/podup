//! The behaviour of the library podup used before, for comparison in tests.
//!
//! Adapted from libyaml-rs (`src/reader.rs`) and `yaml_serde` (`src/de.rs`);
//! see `yaml/LICENSE-libyaml`.

use std::num::ParseIntError;

use crate::error::{Error, Mark, CONTROL_CHARACTERS};
use crate::policy::Policy;
use crate::reader::{is_printable, step};
use crate::resolve::{digits_with_leading_zero, Integer};

/// libyaml reads its input in blocks of this many bytes and checks a whole
/// block before reading any of it.
const BLOCK: usize = 16 * 1024;

pub(crate) struct Legacy;

impl Policy for Legacy {
	fn check_characters(rest: &str, at: Mark) -> Result<(Mark, usize), Error> {
		let mut length = rest.len().min(BLOCK);
		while !rest.is_char_boundary(length) {
			length -= 1;
		}
		let mut tail = &rest[..length];
		let mut end = at;
		let mut characters = 0;
		while let Some(c) = tail.chars().next() {
			if !is_printable(c) {
				return Err(Error::character(CONTROL_CHARACTERS, end.index));
			}
			let before = end.index;
			characters += step(&mut end, tail);
			tail = &tail[end.index - before..];
		}
		Ok((end, characters))
	}

	fn integer(text: &str) -> Option<Integer> {
		unsigned(text, u64::from_str_radix)
			.map(Integer::Unsigned)
			.or_else(|| negative(text, i64::from_str_radix).map(Integer::Signed))
			.or_else(|| unsigned(text, u128::from_str_radix).map(Integer::Unsigned128))
			.or_else(|| negative(text, i128::from_str_radix).map(Integer::Signed128))
	}

	/// The library in use steps over the mark on any line and counts a column.
	fn byte_order_mark(at: Mark) -> Result<usize, Error> {
		Ok(at.column.saturating_add(1))
	}

	/// The library in use numbers an anchor by how many names it knows, so a
	/// redefined name shares its id with the next one.
	fn anchor_id(names: usize, _definitions: usize) -> usize {
		names
	}
}

type Parse<T> = fn(&str, u32) -> Result<T, ParseIntError>;

const PREFIXES: [(&str, u32); 3] = [("0x", 16), ("0o", 8), ("0b", 2)];

fn unsigned<T>(text: &str, parse: Parse<T>) -> Option<T> {
	let unpositive = text.strip_prefix('+').unwrap_or(text);
	for (prefix, radix) in PREFIXES {
		if let Some(rest) = unpositive.strip_prefix(prefix) {
			if rest.starts_with(['+', '-']) {
				return None;
			}
			if let Ok(value) = parse(rest, radix) {
				return Some(value);
			}
		}
	}
	if unpositive.starts_with(['+', '-']) || digits_with_leading_zero(text) {
		return None;
	}
	parse(unpositive, 10).ok()
}

fn negative<T>(text: &str, parse: Parse<T>) -> Option<T> {
	for (prefix, radix) in PREFIXES {
		if let Some(rest) = text
			.strip_prefix('-')
			.and_then(|unsigned| unsigned.strip_prefix(prefix))
		{
			if let Ok(value) = parse(&format!("-{rest}"), radix) {
				return Some(value);
			}
		}
	}
	if digits_with_leading_zero(text) {
		return None;
	}
	parse(text, 10).ok()
}
