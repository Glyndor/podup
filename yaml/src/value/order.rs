//! The order of mappings. Adapted from `yaml_serde` (`src/mapping.rs`); see `yaml/LICENSE-libyaml`.

use std::cmp::Ordering;

use super::{Mapping, Value};

impl PartialOrd for Mapping {
	fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
		let mut mine: Vec<(&Value, &Value)> = self.iter().collect();
		let mut theirs: Vec<(&Value, &Value)> = other.iter().collect();
		// Stable, by key only: keys are unique, so the order of the entries is
		// fixed by the keys alone.
		mine.sort_by(|a, b| total_cmp(a.0, b.0));
		theirs.sort_by(|a, b| total_cmp(a.0, b.0));
		mine.partial_cmp(&theirs)
	}
}

/// A total order over values, used only to sort the keys of a mapping.
fn total_cmp(a: &Value, b: &Value) -> Ordering {
	match (a, b) {
		(Value::Null, Value::Null) => Ordering::Equal,
		(Value::Null, _) => Ordering::Less,
		(_, Value::Null) => Ordering::Greater,
		(Value::Bool(a), Value::Bool(b)) => a.cmp(b),
		(Value::Bool(_), _) => Ordering::Less,
		(_, Value::Bool(_)) => Ordering::Greater,
		(Value::Number(a), Value::Number(b)) => a.total_cmp(b),
		(Value::Number(_), _) => Ordering::Less,
		(_, Value::Number(_)) => Ordering::Greater,
		(Value::String(a), Value::String(b)) => a.cmp(b),
		(Value::String(_), _) => Ordering::Less,
		(_, Value::String(_)) => Ordering::Greater,
		(Value::Sequence(a), Value::Sequence(b)) => lexicographic(a.iter(), b.iter(), total_cmp),
		(Value::Sequence(_), _) => Ordering::Less,
		(_, Value::Sequence(_)) => Ordering::Greater,
		(Value::Mapping(a), Value::Mapping(b)) => lexicographic(a.iter(), b.iter(), |x, y| {
			total_cmp(x.0, y.0).then_with(|| total_cmp(x.1, y.1))
		}),
		(Value::Mapping(_), _) => Ordering::Less,
		(_, Value::Mapping(_)) => Ordering::Greater,
		(Value::Tagged(a), Value::Tagged(b)) => a
			.tag
			.cmp(&b.tag)
			.then_with(|| total_cmp(&a.value, &b.value)),
	}
}

/// Element by element; the shorter one first.
fn lexicographic<T>(
	mut this: impl Iterator<Item = T>,
	mut other: impl Iterator<Item = T>,
	mut compare: impl FnMut(T, T) -> Ordering,
) -> Ordering {
	loop {
		let Some(x) = this.next() else {
			return if other.next().is_none() {
				Ordering::Equal
			} else {
				Ordering::Less
			};
		};
		let Some(y) = other.next() else {
			return Ordering::Greater;
		};
		match compare(x, y) {
			Ordering::Equal => {}
			non_equal => return non_equal,
		}
	}
}

#[cfg(test)]
#[path = "order_tests.rs"]
mod tests;
