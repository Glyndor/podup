//! Mappings. Adapted from `yaml_serde` (`src/mapping.rs`); see `yaml/LICENSE-libyaml`.

use std::hash::{BuildHasher, Hash, Hasher, RandomState};
use std::sync::OnceLock;

use indexmap::IndexMap;

use super::Value;

/// A mapping of values to values. It keeps the order of insertion; equality and
/// hashing ignore the order.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Mapping {
	pub(super) map: IndexMap<Value, Value>,
}

impl Mapping {
	/// An empty mapping.
	pub fn new() -> Self {
		Self::default()
	}

	/// An empty mapping with room for `capacity` entries.
	pub fn with_capacity(capacity: usize) -> Self {
		Mapping {
			map: IndexMap::with_capacity(capacity),
		}
	}

	/// Inserts an entry. An existing key keeps its place and its old key, and
	/// the old value is returned.
	pub fn insert(&mut self, key: Value, value: Value) -> Option<Value> {
		self.map.insert(key, value)
	}

	/// The number of entries.
	pub fn len(&self) -> usize {
		self.map.len()
	}

	/// Whether there are no entries.
	pub fn is_empty(&self) -> bool {
		self.map.is_empty()
	}
}

impl FromIterator<(Value, Value)> for Mapping {
	/// A later entry with an existing key replaces the value, and the key
	/// keeps the place of the first one.
	fn from_iter<I: IntoIterator<Item = (Value, Value)>>(iter: I) -> Self {
		Mapping {
			map: IndexMap::from_iter(iter),
		}
	}
}

/// The per-entry hashers are keyed once per process. The old type used fixed
/// keys, which let a file craft mappings whose entry hashes collide; the hash
/// value is not visible to a user, so only the collisions differ.
fn entry_state() -> &'static RandomState {
	static STATE: OnceLock<RandomState> = OnceLock::new();
	STATE.get_or_init(RandomState::new)
}

// The entry hashes are combined with XOR, so the order of the entries does not
// matter.
impl Hash for Mapping {
	fn hash<H: Hasher>(&self, state: &mut H) {
		let mut xor = 0;
		for (key, value) in &self.map {
			let mut entry = entry_state().build_hasher();
			key.hash(&mut entry);
			value.hash(&mut entry);
			xor ^= entry.finish();
		}
		xor.hash(state);
	}
}

#[cfg(test)]
#[path = "mapping_tests.rs"]
mod tests;
