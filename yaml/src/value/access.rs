//! What a value holds. Adapted from `yaml_serde` (`src/value/mod.rs`); see `yaml/LICENSE-libyaml`.

use super::{Mapping, Sequence, Value};

impl Value {
	/// Whether the value is null, looking through tags.
	pub fn is_null(&self) -> bool {
		matches!(self.untag_ref(), Value::Null)
	}

	/// The boolean, looking through tags.
	pub fn as_bool(&self) -> Option<bool> {
		match self.untag_ref() {
			Value::Bool(boolean) => Some(*boolean),
			_ => None,
		}
	}

	/// The integer as `i64`, looking through tags.
	pub fn as_i64(&self) -> Option<i64> {
		match self.untag_ref() {
			Value::Number(number) => number.as_i64(),
			_ => None,
		}
	}

	/// The integer as `u64`, looking through tags.
	pub fn as_u64(&self) -> Option<u64> {
		match self.untag_ref() {
			Value::Number(number) => number.as_u64(),
			_ => None,
		}
	}

	/// The number as `f64`, looking through tags.
	pub fn as_f64(&self) -> Option<f64> {
		match self.untag_ref() {
			Value::Number(number) => number.as_f64(),
			_ => None,
		}
	}

	/// The string, looking through tags.
	pub fn as_str(&self) -> Option<&str> {
		match self.untag_ref() {
			Value::String(text) => Some(text),
			_ => None,
		}
	}

	/// The sequence, looking through tags.
	pub fn as_sequence(&self) -> Option<&Sequence> {
		match self.untag_ref() {
			Value::Sequence(elements) => Some(elements),
			_ => None,
		}
	}

	/// The mapping, looking through tags.
	pub fn as_mapping(&self) -> Option<&Mapping> {
		match self.untag_ref() {
			Value::Mapping(mapping) => Some(mapping),
			_ => None,
		}
	}

	/// The mapping, mutably, looking through tags.
	pub fn as_mapping_mut(&mut self) -> Option<&mut Mapping> {
		match self.untag_mut() {
			Value::Mapping(mapping) => Some(mapping),
			_ => None,
		}
	}
}

#[cfg(test)]
#[path = "access_tests.rs"]
mod tests;
