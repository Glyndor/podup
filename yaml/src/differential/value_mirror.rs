//! The same value in the old type and in ours.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::panic::{catch_unwind, AssertUnwindSafe};

use crate::number::Number;
use crate::value::{Mapping, Tag, TaggedValue, Value};

pub(crate) type Old = yaml_serde::Value;

/// The old library's reading of `text`.
pub(crate) fn old(text: &str) -> Old {
	yaml_serde::from_str::<Old>(text).expect(text)
}

/// Our value with the shape, order, tags and number kinds of `value`.
pub(crate) fn from_old(value: &Old) -> Value {
	match value {
		Old::Null => Value::Null,
		Old::Bool(boolean) => Value::Bool(*boolean),
		Old::Number(number) => Value::Number(number_from_old(number)),
		Old::String(text) => Value::String(text.clone()),
		Old::Sequence(elements) => Value::Sequence(elements.iter().map(from_old).collect()),
		Old::Mapping(mapping) => {
			let mut out = Mapping::new();
			for (key, value) in mapping {
				out.insert(from_old(key), from_old(value));
			}
			Value::Mapping(out)
		}
		Old::Tagged(tagged) => Value::Tagged(Box::new(TaggedValue {
			tag: Tag::new(tagged.tag.to_string()),
			value: from_old(&tagged.value),
		})),
	}
}

/// The kind the old type gives the number: unsigned, then signed, then float.
fn number_from_old(number: &yaml_serde::Number) -> Number {
	if let Some(value) = number.as_u64() {
		Number::from(value)
	} else if let Some(value) = number.as_i64() {
		Number::from(value)
	} else {
		Number::from(number.as_f64().unwrap_or(f64::NAN))
	}
}

pub(crate) fn both(text: &str) -> (Old, Value) {
	let old = old(text);
	let new = from_old(&old);
	(old, new)
}

pub(crate) fn hash_of<T: Hash + ?Sized>(value: &T) -> u64 {
	let mut hasher = DefaultHasher::new();
	value.hash(&mut hasher);
	hasher.finish()
}

/// The message of the panic `run` raises, or `None` when it does not panic.
pub(crate) fn panic_text(run: impl FnOnce()) -> Option<String> {
	let payload = catch_unwind(AssertUnwindSafe(run)).err()?;
	if let Some(text) = payload.downcast_ref::<String>() {
		return Some(text.clone());
	}
	Some(
		payload
			.downcast_ref::<&str>()
			.map_or_else(String::new, |text| (*text).to_string()),
	)
}
