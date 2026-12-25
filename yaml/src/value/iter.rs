//! The iterators of a mapping. Adapted from `yaml_serde` (`src/mapping.rs`); see `yaml/LICENSE-libyaml`.

use indexmap::map;

use super::{Mapping, Value};

macro_rules! delegate_iterator {
	($name:ident $(<$life:lifetime>)?, $item:ty) => {
		impl $(<$life>)? Iterator for $name $(<$life>)? {
			type Item = $item;
			fn next(&mut self) -> Option<Self::Item> {
				self.iter.next()
			}
			fn size_hint(&self) -> (usize, Option<usize>) {
				self.iter.size_hint()
			}
		}

		impl $(<$life>)? ExactSizeIterator for $name $(<$life>)? {
			fn len(&self) -> usize {
				self.iter.len()
			}
		}
	};
}

/// Iterator over the entries of a mapping, in insertion order.
pub struct Iter<'a> {
	iter: map::Iter<'a, Value, Value>,
}

/// Iterator over the entries of a mapping, with mutable values.
pub struct IterMut<'a> {
	iter: map::IterMut<'a, Value, Value>,
}

/// Iterator over the entries of a mapping by value.
pub struct IntoIter {
	iter: map::IntoIter<Value, Value>,
}

/// Iterator over the keys of a mapping.
pub struct Keys<'a> {
	iter: map::Keys<'a, Value, Value>,
}

/// Iterator over the values of a mapping.
pub struct Values<'a> {
	iter: map::Values<'a, Value, Value>,
}

/// Iterator over the values of a mapping, mutably.
pub struct ValuesMut<'a> {
	iter: map::ValuesMut<'a, Value, Value>,
}

delegate_iterator!(Iter<'a>, (&'a Value, &'a Value));
delegate_iterator!(IterMut<'a>, (&'a Value, &'a mut Value));
delegate_iterator!(IntoIter, (Value, Value));
delegate_iterator!(Keys<'a>, &'a Value);
delegate_iterator!(Values<'a>, &'a Value);
delegate_iterator!(ValuesMut<'a>, &'a mut Value);

impl Mapping {
	/// The entries in insertion order.
	pub fn iter(&self) -> Iter<'_> {
		Iter {
			iter: self.map.iter(),
		}
	}

	/// The entries in insertion order, with mutable values.
	pub fn iter_mut(&mut self) -> IterMut<'_> {
		IterMut {
			iter: self.map.iter_mut(),
		}
	}

	/// The keys in insertion order.
	pub fn keys(&self) -> Keys<'_> {
		Keys {
			iter: self.map.keys(),
		}
	}

	/// The values in insertion order.
	pub fn values(&self) -> Values<'_> {
		Values {
			iter: self.map.values(),
		}
	}

	/// The values in insertion order, mutably.
	pub fn values_mut(&mut self) -> ValuesMut<'_> {
		ValuesMut {
			iter: self.map.values_mut(),
		}
	}
}

impl<'a> IntoIterator for &'a Mapping {
	type Item = (&'a Value, &'a Value);
	type IntoIter = Iter<'a>;

	fn into_iter(self) -> Self::IntoIter {
		self.iter()
	}
}

impl<'a> IntoIterator for &'a mut Mapping {
	type Item = (&'a Value, &'a mut Value);
	type IntoIter = IterMut<'a>;

	fn into_iter(self) -> Self::IntoIter {
		self.iter_mut()
	}
}

impl IntoIterator for Mapping {
	type Item = (Value, Value);
	type IntoIter = IntoIter;

	fn into_iter(self) -> Self::IntoIter {
		IntoIter {
			iter: self.map.into_iter(),
		}
	}
}

#[cfg(test)]
#[path = "iter_tests.rs"]
mod tests;
