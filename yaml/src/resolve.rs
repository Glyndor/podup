//! What a plain scalar is: null, a boolean, an integer, a float or a string.
//!
//! Adapted from `yaml_serde` (`src/de.rs`); see `yaml/LICENSE-libyaml`.

use crate::policy::{Policy, Shipped};

/// An integer, in the narrowest kind that holds it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Integer {
	/// Zero or positive, within 64 bits.
	Unsigned(u64),
	/// Written with `-`, within 64 bits.
	Signed(i64),
	/// Positive, past 64 bits.
	Unsigned128(u128),
	/// Negative, past 64 bits.
	Signed128(i128),
}

/// The type of a plain scalar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Resolved<'a> {
	/// Empty, `~` or a spelling of null.
	Null,
	/// `true` or `false`.
	Bool(bool),
	/// An integer.
	Integer(Integer),
	/// A float, infinities and NaN included.
	Float(f64),
	/// Anything else, as written.
	String(&'a str),
}

/// Type a plain scalar, in the order null, boolean, integer, float, string.
pub fn plain(text: &str) -> Resolved<'_> {
	plain_with::<Shipped>(text)
}

pub(crate) fn plain_with<P: Policy>(text: &str) -> Resolved<'_> {
	if text.is_empty() || null(text) {
		return Resolved::Null;
	}
	if let Some(value) = boolean(text) {
		return Resolved::Bool(value);
	}
	if let Some(value) = P::integer(text) {
		return Resolved::Integer(value);
	}
	if !digits_with_leading_zero(text) {
		if let Some(value) = float(text) {
			return Resolved::Float(value);
		}
	}
	Resolved::String(text)
}

/// A spelling of null. The empty string is not one here: `!!null ""` is refused.
pub fn null(text: &str) -> bool {
	matches!(text, "null" | "Null" | "NULL" | "~")
}

/// A spelling of a boolean.
pub fn boolean(text: &str) -> Option<bool> {
	match text {
		"true" | "True" | "TRUE" => Some(true),
		"false" | "False" | "FALSE" => Some(false),
		_ => None,
	}
}

/// The integer `text` spells, as `!!int` reads it.
pub fn integer(text: &str) -> Option<Integer> {
	Shipped::integer(text)
}

/// The float `text` spells, as `!!float` reads it.
pub fn float(text: &str) -> Option<f64> {
	let unpositive = match text.strip_prefix('+') {
		Some(rest) if rest.starts_with(['+', '-']) => return None,
		Some(rest) => rest,
		None => text,
	};
	if matches!(unpositive, ".inf" | ".Inf" | ".INF") {
		return Some(f64::INFINITY);
	}
	if matches!(text, "-.inf" | "-.Inf" | "-.INF") {
		return Some(f64::NEG_INFINITY);
	}
	if matches!(text, ".nan" | ".NaN" | ".NAN") {
		return Some(f64::NAN.copysign(1.0));
	}
	unpositive
		.parse::<f64>()
		.ok()
		.filter(|value| value.is_finite())
}

/// A sign, a zero and more digits: a string, never a number.
pub fn digits_with_leading_zero(text: &str) -> bool {
	let unsigned = text.strip_prefix(['-', '+']).unwrap_or(text);
	unsigned.len() > 1 && unsigned.starts_with('0') && unsigned.bytes().all(|b| b.is_ascii_digit())
}

/// Parse `digits` in `radix` into the narrowest kind that holds the value.
pub(crate) fn in_widths(digits: &str, radix: u32) -> Option<Integer> {
	if let Ok(value) = u64::from_str_radix(digits, radix) {
		return Some(Integer::Unsigned(value));
	}
	if let Ok(value) = i64::from_str_radix(digits, radix) {
		return Some(Integer::Signed(value));
	}
	if let Ok(value) = u128::from_str_radix(digits, radix) {
		return Some(Integer::Unsigned128(value));
	}
	i128::from_str_radix(digits, radix)
		.ok()
		.map(Integer::Signed128)
}

#[cfg(test)]
#[path = "resolve_tests.rs"]
mod tests;
