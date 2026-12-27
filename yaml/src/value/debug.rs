//! `Debug` of values and mappings. Adapted from `yaml_serde` (`src/value/debug.rs`);
//! see `yaml/LICENSE-libyaml`.

use std::fmt::{self, Debug, Display};

use super::{Mapping, Value};
use crate::number::Number;

impl Debug for Value {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			Value::Null => formatter.write_str("Null"),
			Value::Bool(boolean) => write!(formatter, "Bool({boolean})"),
			Value::Number(number) => write!(formatter, "Number({number})"),
			Value::String(string) => write!(formatter, "String({string:?})"),
			Value::Sequence(sequence) => {
				formatter.write_str("Sequence ")?;
				formatter.debug_list().entries(sequence).finish()
			}
			Value::Mapping(mapping) => Debug::fmt(mapping, formatter),
			Value::Tagged(tagged) => Debug::fmt(tagged, formatter),
		}
	}
}

/// A number as a key: without `Number(..)` around it.
struct DisplayNumber<'a>(&'a Number);

impl Debug for DisplayNumber<'_> {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		Display::fmt(self.0, formatter)
	}
}

impl Debug for Mapping {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		formatter.write_str("Mapping ")?;
		let mut debug = formatter.debug_map();
		for (key, value) in &self.map {
			let number;
			debug.entry(
				match key {
					Value::Bool(boolean) => boolean,
					Value::Number(found) => {
						number = DisplayNumber(found);
						&number
					}
					Value::String(string) => string,
					_ => key,
				},
				value,
			);
		}
		debug.finish()
	}
}
