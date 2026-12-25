//! A YAML number and the text it is written as.
//!
//! Adapted from `yaml_serde` (`src/number.rs`); see `yaml/LICENSE-libyaml`.

use std::cmp::Ordering;
use std::fmt;
use std::hash::{Hash, Hasher};

#[derive(Clone, Copy, Debug)]
enum Repr {
	Unsigned(u64),
	/// Always below zero.
	Negative(i64),
	Float(f64),
}

/// An integer or a float.
#[derive(Clone, Copy)]
pub struct Number(Repr);

impl Number {
	/// An integer that fits `i64`.
	pub fn is_i64(&self) -> bool {
		self.as_i64().is_some()
	}

	/// An integer that fits `u64`.
	pub fn is_u64(&self) -> bool {
		self.as_u64().is_some()
	}

	/// A float.
	pub fn is_f64(&self) -> bool {
		matches!(self.0, Repr::Float(_))
	}

	/// The integer value, when it fits `i64`.
	pub fn as_i64(&self) -> Option<i64> {
		match self.0 {
			Repr::Unsigned(value) => i64::try_from(value).ok(),
			Repr::Negative(value) => Some(value),
			Repr::Float(_) => None,
		}
	}

	/// The integer value, when it fits `u64`.
	pub fn as_u64(&self) -> Option<u64> {
		match self.0 {
			Repr::Unsigned(value) => Some(value),
			Repr::Negative(_) | Repr::Float(_) => None,
		}
	}

	/// The value as a float.
	pub fn as_f64(&self) -> Option<f64> {
		Some(match self.0 {
			Repr::Unsigned(value) => value as f64,
			Repr::Negative(value) => value as f64,
			Repr::Float(value) => value,
		})
	}

	/// A float that is not a number.
	pub fn is_nan(&self) -> bool {
		matches!(self.0, Repr::Float(value) if value.is_nan())
	}

	/// A float that is infinite.
	pub fn is_infinite(&self) -> bool {
		matches!(self.0, Repr::Float(value) if value.is_infinite())
	}

	/// An integer, or a float that is neither infinite nor NaN.
	pub fn is_finite(&self) -> bool {
		match self.0 {
			Repr::Float(value) => value.is_finite(),
			Repr::Unsigned(_) | Repr::Negative(_) => true,
		}
	}

	/// The order used to sort numbers of different kinds: negative integers,
	/// then the other integers, then floats with NaN last.
	pub fn total_cmp(&self, other: &Self) -> Ordering {
		match (self.0, other.0) {
			(Repr::Unsigned(a), Repr::Unsigned(b)) => a.cmp(&b),
			(Repr::Negative(a), Repr::Negative(b)) => a.cmp(&b),
			(Repr::Negative(_), Repr::Unsigned(_)) => Ordering::Less,
			(Repr::Unsigned(_), Repr::Negative(_)) => Ordering::Greater,
			(Repr::Float(a), Repr::Float(b)) => a
				.partial_cmp(&b)
				.unwrap_or_else(|| a.is_nan().cmp(&b.is_nan())),
			(_, Repr::Float(_)) => Ordering::Less,
			(Repr::Float(_), _) => Ordering::Greater,
		}
	}
}

macro_rules! from_signed {
	($($kind:ty)*) => {$(
		impl From<$kind> for Number {
			fn from(value: $kind) -> Self {
				match u64::try_from(value) {
					Ok(value) => Number(Repr::Unsigned(value)),
					Err(_) => Number(Repr::Negative(value as i64)),
				}
			}
		}
	)*};
}

macro_rules! from_unsigned {
	($($kind:ty)*) => {$(
		impl From<$kind> for Number {
			fn from(value: $kind) -> Self {
				Number(Repr::Unsigned(value as u64))
			}
		}
	)*};
}

from_signed!(i8 i16 i32 i64 isize);
from_unsigned!(u8 u16 u32 u64 usize);

impl From<f32> for Number {
	fn from(value: f32) -> Self {
		Number::from(f64::from(value))
	}
}

impl From<f64> for Number {
	fn from(value: f64) -> Self {
		// YAML has one NaN.
		let value = if value.is_nan() {
			f64::NAN.copysign(1.0)
		} else {
			value
		};
		Number(Repr::Float(value))
	}
}

/// NaN equals NaN, so a mapping cannot hold two of them; an integer never
/// equals a float.
impl PartialEq for Number {
	fn eq(&self, other: &Self) -> bool {
		match (self.0, other.0) {
			(Repr::Unsigned(a), Repr::Unsigned(b)) => a == b,
			(Repr::Negative(a), Repr::Negative(b)) => a == b,
			(Repr::Float(a), Repr::Float(b)) => a == b || (a.is_nan() && b.is_nan()),
			_ => false,
		}
	}
}

impl Eq for Number {}

impl PartialOrd for Number {
	fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
		match (self.0, other.0) {
			(Repr::Float(a), Repr::Float(b)) if !(a.is_nan() && b.is_nan()) => a.partial_cmp(&b),
			_ => Some(self.total_cmp(other)),
		}
	}
}

impl Hash for Number {
	fn hash<H: Hasher>(&self, state: &mut H) {
		match self.0 {
			Repr::Unsigned(value) => value.hash(state),
			Repr::Negative(value) => value.hash(state),
			Repr::Float(value) => {
				// The two zeros are equal and so are all NaNs.
				let value = if value == 0.0 {
					0.0
				} else if value.is_nan() {
					f64::NAN
				} else {
					value
				};
				value.to_bits().hash(state);
			}
		}
	}
}

/// `Number(42)`, the number written as `Display` writes it.
impl fmt::Debug for Number {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(f, "Number({self})")
	}
}

impl fmt::Display for Number {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self.0 {
			Repr::Unsigned(value) => write!(f, "{value}"),
			Repr::Negative(value) => write!(f, "{value}"),
			Repr::Float(value) if value.is_nan() => f.write_str(".nan"),
			Repr::Float(value) if value.is_infinite() => {
				f.write_str(if value < 0.0 { "-.inf" } else { ".inf" })
			}
			Repr::Float(value) => f.write_str(&float_text(value)),
		}
	}
}

/// The text of a float: its shortest digits, in positional form from `1e-5` to
/// below `1e16` and with an exponent outside that, for a finite value; `.nan`,
/// `.inf` or `-.inf` for the others, as the library in use writes them.
pub fn float_text(value: f64) -> String {
	if value.is_nan() {
		return ".nan".to_string();
	}
	if value.is_infinite() {
		return if value < 0.0 { "-.inf" } else { ".inf" }.to_string();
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
	let length = i32::try_from(digits.len()).unwrap_or(i32::MAX);
	// Where the decimal point falls, counted in digits from the first one.
	let point = exponent.saturating_add(1);
	let count = |n: i32| usize::try_from(n).unwrap_or(0);
	if length <= point && point <= 16 {
		let zeros = "0".repeat(count(point.saturating_sub(length)));
		format!("{sign}{digits}{zeros}.0")
	} else if 0 < point && point <= 16 {
		let (whole, fraction) = digits.split_at(count(point));
		format!("{sign}{whole}.{fraction}")
	} else if -5 < point && point <= 0 {
		let zeros = "0".repeat(count(point.saturating_neg()));
		format!("{sign}0.{zeros}{digits}")
	} else {
		let (first, rest) = digits.split_at(1);
		let dot = if rest.is_empty() { "" } else { "." };
		format!("{sign}{first}{dot}{rest}e{exponent}")
	}
}

/// Whether the exact decimal of `magnitude` can hold a tie at the shortest
/// length. The shortest form has at most 17 digits and a tie is one digit
/// more, so the exact value has at most 18 significant digits. For a whole
/// number `2^e * m` with `m` odd that means `5^(e+1)` divides `m`; for a
/// fraction `m * 2^-k` it means `m * 5^k < 10^18`. Only values that pass this
/// cheap test pay for the exact expansion in `tie_candidate`.
fn can_tie(magnitude: f64) -> bool {
	let bits = magnitude.to_bits();
	let biased = i32::try_from((bits >> 52) & 0x7ff).unwrap_or(0);
	let fraction = bits & ((1u64 << 52) - 1);
	let (mut odd, mut exp2) = if biased == 0 {
		(fraction, -1074)
	} else {
		(fraction | (1u64 << 52), biased - 1075)
	};
	if odd == 0 {
		return false;
	}
	let zeros = odd.trailing_zeros();
	odd >>= zeros;
	exp2 += i32::try_from(zeros).unwrap_or(0);
	if exp2 >= 0 {
		let Ok(power) = u32::try_from(exp2 + 1) else {
			return false;
		};
		5u64.checked_pow(power).is_some_and(|five| odd % five == 0)
	} else {
		let power = u32::try_from(-exp2).unwrap_or(u32::MAX);
		5u128
			.checked_pow(power)
			.and_then(|five| five.checked_mul(u128::from(odd)))
			.is_some_and(|exact| exact < 1_000_000_000_000_000_000)
	}
}

/// The digits a float prints as. Rust's shortest digits are one of two
/// candidates of their length when the exact value lies exactly halfway
/// between them; the library in use takes the candidate with an even last
/// digit, so that one is used when it reads back as the same value.
fn even_tie(magnitude: f64, digits: String, exponent: i32) -> (String, i32) {
	if !can_tie(magnitude) {
		return (digits, exponent);
	}
	tie_candidate(magnitude, &digits, exponent).unwrap_or((digits, exponent))
}

/// The even candidate of an exact tie, or `None` when the value is not a tie
/// at this length. The exact expansion is taken to 800 digits after the first,
/// which covers every finite `f64`.
fn tie_candidate(magnitude: f64, digits: &str, exponent: i32) -> Option<(String, i32)> {
	let exact = format!("{magnitude:.800e}");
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
	let lower = truncated.to_string();
	let (chosen, chosen_exponent) = if lower.bytes().last()? % 2 == 0 {
		(lower, exponent)
	} else {
		increment(truncated, exponent)?
	};
	let (first, rest) = chosen.split_at(1);
	let text = if rest.is_empty() {
		format!("{first}e{chosen_exponent}")
	} else {
		format!("{first}.{rest}e{chosen_exponent}")
	};
	if text.parse::<f64>().ok()?.to_bits() != magnitude.to_bits() {
		return None;
	}
	Some((chosen.trim_end_matches('0').to_string(), chosen_exponent))
}

/// `digits` as a number one unit higher, with the exponent that goes with it.
fn increment(digits: &str, exponent: i32) -> Option<(String, i32)> {
	let mut out = Vec::with_capacity(digits.len());
	let mut carry = true;
	for &byte in digits.as_bytes().iter().rev() {
		if carry && byte == b'9' {
			out.push(b'0');
		} else if carry {
			out.push(byte + 1);
			carry = false;
		} else {
			out.push(byte);
		}
	}
	if carry {
		let mut ten = vec![b'1'];
		ten.resize(digits.len(), b'0');
		return Some((String::from_utf8(ten).ok()?, exponent.checked_add(1)?));
	}
	out.reverse();
	Some((String::from_utf8(out).ok()?, exponent))
}

#[cfg(test)]
#[path = "number_tests.rs"]
mod tests;
