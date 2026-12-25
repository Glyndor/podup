//! The entry of a key in a mapping. Adapted from `yaml_serde` (`src/mapping.rs`); see `yaml/LICENSE-libyaml`.

use indexmap::map;

use super::{Mapping, Value};

/// Entry for an existing key-value pair or a vacant location to insert one.
pub enum Entry<'a> {
	/// The key is present.
	Occupied(OccupiedEntry<'a>),
	/// The key is absent.
	Vacant(VacantEntry<'a>),
}

/// A view into an occupied entry in a mapping.
pub struct OccupiedEntry<'a> {
	occupied: map::OccupiedEntry<'a, Value, Value>,
}

/// A view into a vacant entry in a mapping.
pub struct VacantEntry<'a> {
	vacant: map::VacantEntry<'a, Value, Value>,
}

impl Mapping {
	/// The entry of `key`, for reading it or inserting it in one lookup.
	pub fn entry(&mut self, key: Value) -> Entry<'_> {
		match self.map.entry(key) {
			map::Entry::Occupied(occupied) => Entry::Occupied(OccupiedEntry { occupied }),
			map::Entry::Vacant(vacant) => Entry::Vacant(VacantEntry { vacant }),
		}
	}
}

impl<'a> Entry<'a> {
	/// The key of the entry.
	pub fn key(&self) -> &Value {
		match self {
			Entry::Vacant(entry) => entry.key(),
			Entry::Occupied(entry) => entry.key(),
		}
	}

	/// The value under the key, inserting `default` first when the key is absent.
	pub fn or_insert(self, default: Value) -> &'a mut Value {
		match self {
			Entry::Vacant(entry) => entry.insert(default),
			Entry::Occupied(entry) => entry.into_mut(),
		}
	}

	/// The value under the key, inserting the result of `default` when the key
	/// is absent.
	pub fn or_insert_with<F: FnOnce() -> Value>(self, default: F) -> &'a mut Value {
		match self {
			Entry::Vacant(entry) => entry.insert(default()),
			Entry::Occupied(entry) => entry.into_mut(),
		}
	}
}

impl<'a> OccupiedEntry<'a> {
	/// The key of the entry, as stored.
	pub fn key(&self) -> &Value {
		self.occupied.key()
	}

	/// The value of the entry.
	pub fn get(&self) -> &Value {
		self.occupied.get()
	}

	/// The value of the entry, mutably.
	pub fn get_mut(&mut self) -> &mut Value {
		self.occupied.get_mut()
	}

	/// The value of the entry, mutably, for as long as the mapping is borrowed.
	pub fn into_mut(self) -> &'a mut Value {
		self.occupied.into_mut()
	}
}

impl<'a> VacantEntry<'a> {
	/// The key that `insert` would store.
	pub fn key(&self) -> &Value {
		self.vacant.key()
	}

	/// Stores `value` under the key, last in the mapping.
	pub fn insert(self, value: Value) -> &'a mut Value {
		self.vacant.insert(value)
	}
}

#[cfg(test)]
#[path = "entry_tests.rs"]
mod tests;
