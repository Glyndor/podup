//! What a value asks to be written as.
//!
//! Adapted from `yaml_serde` (`src/ser.rs`, `src/de.rs`); see `yaml/LICENSE-libyaml`.

use crate::emit::analyze::Style;
use crate::resolve::{digits_with_leading_zero, plain, Resolved};

/// The style a string value asks for. Text with a line feed is a block
/// literal. Text that a reader would take as something other than a string
/// is single quoted, so that it reads back as the same string; the layout
/// then decides whether the rest of the text may stay plain.
pub fn requested_style(value: &str) -> Style {
	if value.contains('\n') {
		return Style::Literal;
	}
	let typed = !matches!(plain(value), Resolved::String(_));
	if typed || digits_with_leading_zero(value) || yaml11_integer(value) {
		Style::SingleQuoted
	} else {
		Style::Any
	}
}

/// An integer in a spelling that the old reader took as a number and ours
/// keeps as text: an optional sign, a `0x`, `0o` or `0b` prefix, then digits
/// of that radix that fit in 128 bits.
fn yaml11_integer(text: &str) -> bool {
	let negative = text.starts_with('-');
	let unsigned = text.strip_prefix(['+', '-']).unwrap_or(text);
	let (radix, digits) = if let Some(rest) = unsigned.strip_prefix("0x") {
		(16, rest)
	} else if let Some(rest) = unsigned.strip_prefix("0o") {
		(8, rest)
	} else if let Some(rest) = unsigned.strip_prefix("0b") {
		(2, rest)
	} else {
		return false;
	};
	if digits.is_empty() || !digits.chars().all(|c| c.is_digit(radix)) {
		return false;
	}
	if negative {
		i128::from_str_radix(&format!("-{digits}"), radix).is_ok()
	} else {
		u128::from_str_radix(digits, radix).is_ok()
	}
}

/// The text of an `f32` as the old serializer writes it: the shortest digits
/// that read back as the same value, placed by the rules of `ryu`, which the
/// old serializer used for `f32`. The other values are `.nan`, `.inf` and
/// `-.inf`.
pub fn float32_text(value: f32) -> String {
	if value.is_nan() {
		return ".nan".to_string();
	}
	if value.is_infinite() {
		return (if value < 0.0 { "-.inf" } else { ".inf" }).to_string();
	}
	let scientific = format!("{value:e}");
	let (mantissa, exponent) = scientific
		.split_once('e')
		.unwrap_or((scientific.as_str(), "0"));
	let (sign, mantissa) = match mantissa.strip_prefix('-') {
		Some(rest) => ("-", rest),
		None => ("", mantissa),
	};
	let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
	if digits == "0" {
		return format!("{sign}0.0");
	}
	let exponent: i32 = exponent.parse().unwrap_or(0);
	let (digits, exponent) = even_tie(value.abs(), digits, exponent);
	layout(sign, &digits, exponent)
}

/// Place the digits and exponent of a finite, nonzero value. Positional form
/// is used from `1e-6` up to below `1e13`; outside that range the value is
/// written with an exponent.
fn layout(sign: &str, digits: &str, exponent: i32) -> String {
	let length = i32::try_from(digits.len()).unwrap_or(i32::MAX);
	// Where the decimal point falls, counted in digits from the first one.
	let point = exponent.saturating_add(1);
	let count = |n: i32| usize::try_from(n).unwrap_or(0);
	if length <= point && point <= 13 {
		let zeros = "0".repeat(count(point.saturating_sub(length)));
		format!("{sign}{digits}{zeros}.0")
	} else if 0 < point && point <= 13 {
		let (whole, fraction) = split_at_count(digits, count(point));
		format!("{sign}{whole}.{fraction}")
	} else if -6 < point && point <= 0 {
		let zeros = "0".repeat(count(point.saturating_neg()));
		format!("{sign}0.{zeros}{digits}")
	} else {
		format!("{sign}{}", scientific(digits, exponent))
	}
}

/// `text` cut after its first `n` bytes. The digits are ASCII, so every cut
/// falls on a character boundary.
fn split_at_count(text: &str, n: usize) -> (&str, &str) {
	match (text.get(..n), text.get(n..)) {
		(Some(head), Some(tail)) => (head, tail),
		_ => (text, ""),
	}
}

/// `digits` with a point after the first one and an exponent, as in `1.5e-7`
/// or `1e13`.
fn scientific(digits: &str, exponent: i32) -> String {
	let (first, rest) = split_at_count(digits, 1);
	let dot = if rest.is_empty() { "" } else { "." };
	format!("{first}{dot}{rest}e{exponent}")
}

/// The digits of a value with an exact tie resolved as the old library does.
/// When the exact value lies halfway between two candidates of the shortest
/// length, the candidate with an even last digit is used, provided that it
/// reads back as the same `f32`.
fn even_tie(magnitude: f32, digits: String, exponent: i32) -> (String, i32) {
	tie_candidate(magnitude, &digits, exponent).unwrap_or((digits, exponent))
}

/// The even candidate of an exact tie, or `None` when the value is not a tie
/// at this length. The exact expansion of an `f32` has at most about 110
/// significant digits, so 200 digits after the point cover all of it.
fn tie_candidate(magnitude: f32, digits: &str, exponent: i32) -> Option<(String, i32)> {
	let exact = format!("{:.200e}", f64::from(magnitude));
	let (mantissa, exact_exponent) = exact.split_once('e')?;
	if exact_exponent.parse::<i32>().ok()? != exponent {
		return None;
	}
	let all: String = mantissa.chars().filter(char::is_ascii_digit).collect();
	let length = digits.len();
	let truncated = all.get(..length)?;
	let mut after = all.get(length..)?.bytes();
	if after.next() != Some(b'5') || after.any(|byte| byte != b'0') {
		return None;
	}
	let (chosen, chosen_exponent) = if truncated.bytes().last()? % 2 == 0 {
		(truncated.to_string(), exponent)
	} else {
		increment(truncated, exponent)?
	};
	let trimmed = chosen.trim_end_matches('0');
	let reads_back = scientific(trimmed, chosen_exponent)
		.parse::<f32>()
		.ok()?
		.to_bits()
		== magnitude.to_bits();
	if !reads_back {
		return None;
	}
	Some((trimmed.to_string(), chosen_exponent))
}

/// `digits` as a number one unit higher, with the exponent of its first digit.
/// A carry out of the first digit raises the exponent and adds a leading one.
fn increment(digits: &str, exponent: i32) -> Option<(String, i32)> {
	let mut bytes: Vec<u8> = digits.bytes().collect();
	let mut carry = true;
	for byte in bytes.iter_mut().rev() {
		if *byte == b'9' {
			*byte = b'0';
		} else {
			*byte = (*byte).checked_add(1)?;
			carry = false;
			break;
		}
	}
	let mut exponent = exponent;
	if carry {
		bytes.insert(0, b'1');
		exponent = exponent.checked_add(1)?;
	}
	Some((String::from_utf8(bytes).ok()?, exponent))
}

#[cfg(test)]
#[path = "style_tests.rs"]
mod tests;
