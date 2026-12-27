//! Indexing into a value. Adapted from `yaml_serde` (`src/value/index.rs`); see `yaml/LICENSE-libyaml`.

use std::fmt::Debug;
use std::ops;

use super::mapping_key::sealed::Sealed;
use super::{Mapping, MappingIndex, Value};

/// What a value can be indexed by: a position in a sequence, or a key of a
/// mapping, which is a value or a string.
pub trait Index: Sealed {
	#[doc(hidden)]
	fn index_into<'v>(&self, value: &'v Value) -> Option<&'v Value>;
	#[doc(hidden)]
	fn index_into_mut<'v>(&self, value: &'v mut Value) -> Option<&'v mut Value>;
	#[doc(hidden)]
	fn index_or_insert<'v>(&self, value: &'v mut Value) -> &'v mut Value;
}

/// The kind of a value, for the panic messages.
fn kind(value: &Value) -> &'static str {
	match value {
		Value::Null => "null",
		Value::Bool(_) => "boolean",
		Value::Number(_) => "number",
		Value::String(_) => "string",
		Value::Sequence(_) => "sequence",
		Value::Mapping(_) => "mapping",
		Value::Tagged(_) => "tagged",
	}
}

// The panics are the old library's behaviour for `[] =` on a sequence that is
// too short or on a value that cannot hold the index.
impl Index for usize {
	fn index_into<'v>(&self, value: &'v Value) -> Option<&'v Value> {
		match value.untag_ref() {
			Value::Sequence(elements) => elements.get(*self),
			Value::Mapping(mapping) => mapping.get(Value::Number((*self).into())),
			_ => None,
		}
	}

	fn index_into_mut<'v>(&self, value: &'v mut Value) -> Option<&'v mut Value> {
		match value.untag_mut() {
			Value::Sequence(elements) => elements.get_mut(*self),
			Value::Mapping(mapping) => mapping.get_mut(Value::Number((*self).into())),
			_ => None,
		}
	}

	#[allow(clippy::panic)]
	fn index_or_insert<'v>(&self, mut value: &'v mut Value) -> &'v mut Value {
		loop {
			match value {
				Value::Sequence(elements) => {
					let length = elements.len();
					return match elements.get_mut(*self) {
						Some(slot) => slot,
						None => {
							panic!("cannot access index {self} of YAML sequence of length {length}")
						}
					};
				}
				Value::Mapping(mapping) => {
					return mapping
						.entry(Value::Number((*self).into()))
						.or_insert(Value::Null);
				}
				Value::Tagged(tagged) => value = &mut tagged.value,
				_ => panic!("cannot access index {self} of YAML {}", kind(value)),
			}
		}
	}
}

fn index_into_mapping<'v, I>(index: &I, value: &'v Value) -> Option<&'v Value>
where
	I: ?Sized + MappingIndex,
{
	match value.untag_ref() {
		Value::Mapping(mapping) => mapping.get(index),
		_ => None,
	}
}

fn index_into_mut_mapping<'v, I>(index: &I, value: &'v mut Value) -> Option<&'v mut Value>
where
	I: ?Sized + MappingIndex,
{
	match value.untag_mut() {
		Value::Mapping(mapping) => mapping.get_mut(index),
		_ => None,
	}
}

/// A missing key is inserted with a null value. Only an untagged null turns
/// into a mapping; a tagged null, or any other kind, panics.
#[allow(clippy::panic)]
fn index_or_insert_mapping<'v, I>(index: &I, mut value: &'v mut Value) -> &'v mut Value
where
	I: ?Sized + MappingIndex + ToOwned + Debug,
	Value: From<I::Owned>,
{
	if matches!(value, Value::Null) {
		*value = Value::Mapping(Mapping::new());
	}
	loop {
		match value {
			Value::Mapping(mapping) => {
				return mapping
					.entry(index.to_owned().into())
					.or_insert(Value::Null);
			}
			Value::Tagged(tagged) => value = &mut tagged.value,
			_ => panic!("cannot access key {index:?} in YAML {}", kind(value)),
		}
	}
}

impl Index for Value {
	fn index_into<'v>(&self, value: &'v Value) -> Option<&'v Value> {
		index_into_mapping(self, value)
	}

	fn index_into_mut<'v>(&self, value: &'v mut Value) -> Option<&'v mut Value> {
		index_into_mut_mapping(self, value)
	}

	fn index_or_insert<'v>(&self, value: &'v mut Value) -> &'v mut Value {
		index_or_insert_mapping(self, value)
	}
}

impl Index for str {
	fn index_into<'v>(&self, value: &'v Value) -> Option<&'v Value> {
		index_into_mapping(self, value)
	}

	fn index_into_mut<'v>(&self, value: &'v mut Value) -> Option<&'v mut Value> {
		index_into_mut_mapping(self, value)
	}

	fn index_or_insert<'v>(&self, value: &'v mut Value) -> &'v mut Value {
		index_or_insert_mapping(self, value)
	}
}

impl Index for String {
	fn index_into<'v>(&self, value: &'v Value) -> Option<&'v Value> {
		<str as Index>::index_into(self.as_str(), value)
	}

	fn index_into_mut<'v>(&self, value: &'v mut Value) -> Option<&'v mut Value> {
		<str as Index>::index_into_mut(self.as_str(), value)
	}

	fn index_or_insert<'v>(&self, value: &'v mut Value) -> &'v mut Value {
		<str as Index>::index_or_insert(self.as_str(), value)
	}
}

impl<T: ?Sized + Index> Index for &T {
	fn index_into<'v>(&self, value: &'v Value) -> Option<&'v Value> {
		(**self).index_into(value)
	}

	fn index_into_mut<'v>(&self, value: &'v mut Value) -> Option<&'v mut Value> {
		(**self).index_into_mut(value)
	}

	fn index_or_insert<'v>(&self, value: &'v mut Value) -> &'v mut Value {
		(**self).index_or_insert(value)
	}
}

impl Value {
	/// The value at the index, if there is one; a missing key is `None`.
	pub fn get<I: Index>(&self, index: I) -> Option<&Value> {
		index.index_into(self)
	}

	/// The value at the index, mutably, if there is one.
	pub fn get_mut<I: Index>(&mut self, index: I) -> Option<&mut Value> {
		index.index_into_mut(self)
	}
}

impl<I: Index> ops::Index<I> for Value {
	type Output = Value;

	/// A missing index reads as null.
	fn index(&self, index: I) -> &Value {
		static NULL: Value = Value::Null;
		index.index_into(self).unwrap_or(&NULL)
	}
}

impl<I: Index> ops::IndexMut<I> for Value {
	/// A missing key is inserted; see `Index` for the panics.
	fn index_mut(&mut self, index: I) -> &mut Value {
		index.index_or_insert(self)
	}
}

#[cfg(test)]
#[path = "index_tests.rs"]
mod tests;
