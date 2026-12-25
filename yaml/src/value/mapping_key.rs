//! What a mapping is looked up by. Adapted from `yaml_serde` (`src/mapping.rs`); see `yaml/LICENSE-libyaml`.

use std::hash::{Hash, Hasher};
use std::mem;
use std::ops;

use super::{Mapping, Value};

pub(super) mod sealed {
	use super::super::Value;

	pub trait Sealed {}
	impl Sealed for usize {}
	impl Sealed for str {}
	impl Sealed for String {}
	impl Sealed for Value {}
	impl<T: ?Sized + Sealed> Sealed for &T {}
}

/// What a mapping can be looked up by: a value, or a string standing for a
/// string value.
pub trait MappingIndex: sealed::Sealed {
	#[doc(hidden)]
	fn is_key_into(&self, mapping: &Mapping) -> bool;
	#[doc(hidden)]
	fn index_into<'a>(&self, mapping: &'a Mapping) -> Option<&'a Value>;
	#[doc(hidden)]
	fn index_into_mut<'a>(&self, mapping: &'a mut Mapping) -> Option<&'a mut Value>;
	#[doc(hidden)]
	fn swap_remove_from(&self, mapping: &mut Mapping) -> Option<Value>;
}

/// A string that hashes and compares as `Value::String` of it, without one
/// being built.
struct HashLikeValue<'a>(&'a str);

impl indexmap::Equivalent<Value> for HashLikeValue<'_> {
	fn equivalent(&self, key: &Value) -> bool {
		match key {
			Value::String(string) => self.0 == string,
			_ => false,
		}
	}
}

// NOTE: This impl must be consistent with Value's Hash impl.
impl Hash for HashLikeValue<'_> {
	fn hash<H: Hasher>(&self, state: &mut H) {
		const STRING: Value = Value::String(String::new());
		mem::discriminant(&STRING).hash(state);
		self.0.hash(state);
	}
}

impl MappingIndex for Value {
	fn is_key_into(&self, mapping: &Mapping) -> bool {
		mapping.map.contains_key(self)
	}

	fn index_into<'a>(&self, mapping: &'a Mapping) -> Option<&'a Value> {
		mapping.map.get(self)
	}

	fn index_into_mut<'a>(&self, mapping: &'a mut Mapping) -> Option<&'a mut Value> {
		mapping.map.get_mut(self)
	}

	fn swap_remove_from(&self, mapping: &mut Mapping) -> Option<Value> {
		mapping.map.swap_remove(self)
	}
}

impl MappingIndex for str {
	fn is_key_into(&self, mapping: &Mapping) -> bool {
		mapping.map.contains_key(&HashLikeValue(self))
	}

	fn index_into<'a>(&self, mapping: &'a Mapping) -> Option<&'a Value> {
		mapping.map.get(&HashLikeValue(self))
	}

	fn index_into_mut<'a>(&self, mapping: &'a mut Mapping) -> Option<&'a mut Value> {
		mapping.map.get_mut(&HashLikeValue(self))
	}

	fn swap_remove_from(&self, mapping: &mut Mapping) -> Option<Value> {
		mapping.map.swap_remove(&HashLikeValue(self))
	}
}

impl MappingIndex for String {
	fn is_key_into(&self, mapping: &Mapping) -> bool {
		self.as_str().is_key_into(mapping)
	}

	fn index_into<'a>(&self, mapping: &'a Mapping) -> Option<&'a Value> {
		self.as_str().index_into(mapping)
	}

	fn index_into_mut<'a>(&self, mapping: &'a mut Mapping) -> Option<&'a mut Value> {
		self.as_str().index_into_mut(mapping)
	}

	fn swap_remove_from(&self, mapping: &mut Mapping) -> Option<Value> {
		self.as_str().swap_remove_from(mapping)
	}
}

impl<T: ?Sized + MappingIndex> MappingIndex for &T {
	fn is_key_into(&self, mapping: &Mapping) -> bool {
		(**self).is_key_into(mapping)
	}

	fn index_into<'a>(&self, mapping: &'a Mapping) -> Option<&'a Value> {
		(**self).index_into(mapping)
	}

	fn index_into_mut<'a>(&self, mapping: &'a mut Mapping) -> Option<&'a mut Value> {
		(**self).index_into_mut(mapping)
	}

	fn swap_remove_from(&self, mapping: &mut Mapping) -> Option<Value> {
		(**self).swap_remove_from(mapping)
	}
}

impl Mapping {
	/// Whether the key is present.
	pub fn contains_key<I: MappingIndex>(&self, index: I) -> bool {
		index.is_key_into(self)
	}

	/// The value under the key.
	pub fn get<I: MappingIndex>(&self, index: I) -> Option<&Value> {
		index.index_into(self)
	}

	/// The value under the key, mutably.
	pub fn get_mut<I: MappingIndex>(&mut self, index: I) -> Option<&mut Value> {
		index.index_into_mut(self)
	}

	/// Removes the entry. The last entry takes its place.
	pub fn remove<I: MappingIndex>(&mut self, index: I) -> Option<Value> {
		index.swap_remove_from(self)
	}
}

// The old library's `[]` panics on a key that is not there; `get` is the way
// that does not panic, and podup's shipped paths do not write through `[]`.
impl<I: MappingIndex> ops::Index<I> for Mapping {
	type Output = Value;

	#[track_caller]
	#[allow(clippy::panic)]
	fn index(&self, index: I) -> &Value {
		match index.index_into(self) {
			Some(value) => value,
			None => panic!("called `Option::unwrap()` on a `None` value"),
		}
	}
}

// The same panic as `Index`, for the same reason.
impl<I: MappingIndex> ops::IndexMut<I> for Mapping {
	#[track_caller]
	#[allow(clippy::panic)]
	fn index_mut(&mut self, index: I) -> &mut Value {
		match index.index_into_mut(self) {
			Some(value) => value,
			None => panic!("called `Option::unwrap()` on a `None` value"),
		}
	}
}

#[cfg(test)]
#[path = "mapping_key_tests.rs"]
mod tests;
