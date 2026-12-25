//! A YAML value of any shape, as podup reads, changes and writes it.
//!
//! Adapted from `yaml_serde` (`src/value`, `src/mapping.rs`); see `yaml/LICENSE-libyaml`.
//!
//! `Clone`, `PartialEq`, `Hash`, `Debug` and `Drop` recurse over the value. The
//! reader's depth limit bounds what is read from text; a value built by code is
//! as deep as its caller made it.

use std::hash::{Hash, Hasher};
use std::mem;

use crate::number::Number;

mod access;
mod convert;
mod debug;
mod entry;
mod index;
mod iter;
mod mapping;
mod mapping_key;
mod order;
mod tagged;

pub use entry::{Entry, OccupiedEntry, VacantEntry};
pub use index::Index;
pub use iter::{IntoIter, Iter, IterMut, Keys, Values, ValuesMut};
pub use mapping::Mapping;
pub use mapping_key::MappingIndex;
pub use tagged::{Tag, TaggedValue};

/// The elements of a sequence.
pub type Sequence = Vec<Value>;

/// Any YAML value.
#[derive(Clone, Default, PartialEq, PartialOrd)]
pub enum Value {
	/// Null.
	#[default]
	Null,
	/// A boolean.
	Bool(bool),
	/// An integer or a float.
	Number(Number),
	/// A string.
	String(String),
	/// A sequence.
	Sequence(Sequence),
	/// A mapping.
	Mapping(Mapping),
	/// A value behind a tag.
	Tagged(Box<TaggedValue>),
}

impl Eq for Value {}

// The lookup of a mapping by a string depends on this: the discriminant, then
// the payload (`mapping_key.rs`).
impl Hash for Value {
	fn hash<H: Hasher>(&self, state: &mut H) {
		mem::discriminant(self).hash(state);
		match self {
			Value::Null => {}
			Value::Bool(value) => value.hash(state),
			Value::Number(value) => value.hash(state),
			Value::String(value) => value.hash(state),
			Value::Sequence(value) => value.hash(state),
			Value::Mapping(value) => value.hash(state),
			Value::Tagged(value) => value.hash(state),
		}
	}
}
