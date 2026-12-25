//! Values from Rust values, and comparisons with them. Adapted from `yaml_serde` (`src/value/from.rs`, `partial_eq.rs`); see `yaml/LICENSE-libyaml`.

use std::borrow::Cow;

use super::{Mapping, Value};
use crate::number::Number;

macro_rules! from_number {
	($($kind:ty)*) => {$(
		impl From<$kind> for Value {
			fn from(number: $kind) -> Self {
				Value::Number(Number::from(number))
			}
		}
	)*};
}

from_number!(i8 i16 i32 i64 isize u8 u16 u32 u64 usize f32 f64);

impl From<bool> for Value {
	fn from(boolean: bool) -> Self {
		Value::Bool(boolean)
	}
}

impl From<String> for Value {
	fn from(text: String) -> Self {
		Value::String(text)
	}
}

impl From<&str> for Value {
	fn from(text: &str) -> Self {
		Value::String(text.to_string())
	}
}

impl From<Cow<'_, str>> for Value {
	fn from(text: Cow<'_, str>) -> Self {
		Value::String(text.to_string())
	}
}

impl From<Mapping> for Value {
	fn from(mapping: Mapping) -> Self {
		Value::Mapping(mapping)
	}
}

impl<T: Into<Value>> From<Vec<T>> for Value {
	fn from(elements: Vec<T>) -> Self {
		Value::Sequence(elements.into_iter().map(Into::into).collect())
	}
}

impl<T: Clone + Into<Value>> From<&[T]> for Value {
	fn from(elements: &[T]) -> Self {
		Value::Sequence(elements.iter().cloned().map(Into::into).collect())
	}
}

impl<T: Into<Value>> FromIterator<T> for Value {
	fn from_iter<I: IntoIterator<Item = T>>(iter: I) -> Self {
		Value::Sequence(iter.into_iter().map(Into::into).collect())
	}
}

impl PartialEq<str> for Value {
	fn eq(&self, other: &str) -> bool {
		self.as_str() == Some(other)
	}
}

impl PartialEq<&str> for Value {
	fn eq(&self, other: &&str) -> bool {
		self.as_str() == Some(*other)
	}
}

impl PartialEq<String> for Value {
	fn eq(&self, other: &String) -> bool {
		self.as_str() == Some(other.as_str())
	}
}

impl PartialEq<bool> for Value {
	fn eq(&self, other: &bool) -> bool {
		self.as_bool() == Some(*other)
	}
}

// The `as` cast is the identity for the kind that matches the base type and a
// widening for the others, so the lint's suggestion would not compile for all.
macro_rules! partialeq_numeric {
	($conversion:ident, $base:ty, $($kind:ty)*) => {$(
		impl PartialEq<$kind> for Value {
			#[allow(clippy::unnecessary_cast)]
			fn eq(&self, other: &$kind) -> bool {
				self.$conversion().is_some_and(|value| value == (*other as $base))
			}
		}

		impl PartialEq<$kind> for &Value {
			#[allow(clippy::unnecessary_cast)]
			fn eq(&self, other: &$kind) -> bool {
				self.$conversion().is_some_and(|value| value == (*other as $base))
			}
		}

		impl PartialEq<$kind> for &mut Value {
			#[allow(clippy::unnecessary_cast)]
			fn eq(&self, other: &$kind) -> bool {
				self.$conversion().is_some_and(|value| value == (*other as $base))
			}
		}
	)*};
}

partialeq_numeric!(as_i64, i64, i8 i16 i32 i64 isize);
partialeq_numeric!(as_u64, u64, u8 u16 u32 u64 usize);
partialeq_numeric!(as_f64, f64, f32 f64);

#[cfg(test)]
#[path = "convert_tests.rs"]
mod tests;
