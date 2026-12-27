//! Tags. Adapted from `yaml_serde` (`src/value/tagged.rs`); see `yaml/LICENSE-libyaml`.

use std::cmp::Ordering;
use std::fmt;
use std::hash::{Hash, Hasher};

use super::Value;

/// The tag of a value, such as `!reset`.
#[derive(Clone)]
pub struct Tag {
	string: String,
}

impl Tag {
	/// A tag; one leading `!` is not significant.
	///
	/// # Panics
	///
	/// If `string` is empty: YAML has no empty tag.
	pub fn new(string: impl Into<String>) -> Self {
		let string: String = string.into();
		assert!(!string.is_empty(), "empty YAML tag is not allowed");
		Tag { string }
	}
}

/// A tag and the value it is written before.
#[derive(Clone, PartialEq, PartialOrd, Hash, Debug)]
pub struct TaggedValue {
	/// The tag.
	pub tag: Tag,
	/// The value.
	pub value: Value,
}

/// The text without its `!`; a lone `!` stays.
fn nobang(maybe_banged: &str) -> &str {
	match maybe_banged.strip_prefix('!') {
		Some("") | None => maybe_banged,
		Some(unbanged) => unbanged,
	}
}

impl Eq for Tag {}

impl PartialEq for Tag {
	fn eq(&self, other: &Tag) -> bool {
		nobang(&self.string) == nobang(&other.string)
	}
}

impl<T: ?Sized + AsRef<str>> PartialEq<T> for Tag {
	fn eq(&self, other: &T) -> bool {
		nobang(&self.string) == nobang(other.as_ref())
	}
}

impl Ord for Tag {
	fn cmp(&self, other: &Self) -> Ordering {
		nobang(&self.string).cmp(nobang(&other.string))
	}
}

impl PartialOrd for Tag {
	fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
		Some(self.cmp(other))
	}
}

impl Hash for Tag {
	fn hash<H: Hasher>(&self, hasher: &mut H) {
		nobang(&self.string).hash(hasher);
	}
}

impl fmt::Display for Tag {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(formatter, "!{}", nobang(&self.string))
	}
}

impl fmt::Debug for Tag {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		fmt::Display::fmt(self, formatter)
	}
}

impl Value {
	/// The value behind every tag.
	pub(super) fn untag_ref(&self) -> &Self {
		let mut current = self;
		while let Value::Tagged(tagged) = current {
			current = &tagged.value;
		}
		current
	}

	/// The value behind every tag, mutably.
	pub(super) fn untag_mut(&mut self) -> &mut Self {
		let mut current = self;
		while let Value::Tagged(tagged) = current {
			current = &mut tagged.value;
		}
		current
	}
}

#[cfg(test)]
#[path = "tagged_tests.rs"]
mod tests;
