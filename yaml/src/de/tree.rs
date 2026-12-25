//! The conversion of the nodes of one document into a [`Value`]. Collections
//! and aliases are entered through the cursor, so the depth ceiling bounds the
//! recursion. Follows `yaml_serde`'s `de.rs` and `mapping.rs`; see
//! `yaml/LICENSE-libyaml`.

use serde::de::Unexpected;

use super::events::Events;
use super::path::Path;
use crate::document::Node;
use crate::error::{Error, Mark, END_OF_STREAM};
use crate::number::Number;
use crate::parser::Tag;
use crate::policy::Policy;
use crate::resolve::{boolean, float, null, plain_with, Integer, Resolved};
use crate::scanner::ScalarStyle;
use crate::value::{Entry, Mapping, Sequence, Tag as ValueTag, TaggedValue, Value};

#[cfg(test)]
thread_local! {
	/// The number of values the tests have seen built on this thread.
	pub(crate) static BUILT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Build the value of the node at the cursor, and of everything it holds.
pub(crate) fn build<P: Policy>(events: &mut Events<'_>, path: Path<'_>) -> Result<Value, Error> {
	#[cfg(test)]
	BUILT.with(|built| built.set(built.get() + 1));
	let (node, mark) = events.read()?;
	match node {
		Node::Alias(id) => events.replay(*id, |events| {
			build::<P>(events, Path::Alias { parent: &path })
		}),
		Node::Scalar { tag, value, style } => {
			// A local tag names the type of its value in the output; it is not
			// read as a type. A tag with no usable name is read as a type below.
			let name = tag.as_deref().and_then(Tag::local_name);
			let typing = if name.is_some() { None } else { tag.as_deref() };
			let scalar = typed::<P>(value, *style, typing)
				.and_then(value_of)
				.map_err(|error| error.at(mark, &path.to_string()))?;
			Ok(tagged(name, scalar))
		}
		Node::SequenceStart { tag } => {
			let name = tag.as_deref().and_then(Tag::local_name);
			let collection = sequence::<P>(events, mark, path)?;
			Ok(tagged(name, collection))
		}
		Node::MappingStart { tag } => {
			let name = tag.as_deref().and_then(Tag::local_name);
			let collection = mapping::<P>(events, mark, path)?;
			Ok(tagged(name, collection))
		}
		Node::Void => Ok(Value::Null),
		Node::SequenceEnd | Node::MappingEnd => Err(Error::value(END_OF_STREAM, Some(mark))),
	}
}

/// The items of a sequence, in order.
fn sequence<P: Policy>(
	events: &mut Events<'_>,
	mark: Mark,
	path: Path<'_>,
) -> Result<Value, Error> {
	events.enter(mark)?;
	let mut elements = Sequence::new();
	while !matches!(events.peek()?.0, Node::SequenceEnd) {
		let index = elements.len();
		elements.push(build::<P>(
			events,
			Path::Seq {
				parent: &path,
				index,
			},
		)?);
	}
	events.leave();
	events.read()?;
	Ok(Value::Sequence(elements))
}

/// The entries of a mapping. A key that is already present is refused before
/// its value is read, at the start of the mapping.
fn mapping<P: Policy>(events: &mut Events<'_>, mark: Mark, path: Path<'_>) -> Result<Value, Error> {
	events.enter(mark)?;
	let mut map = Mapping::new();
	while !matches!(events.peek()?.0, Node::MappingEnd) {
		// The text of a plain or quoted key names it in the path of its value.
		let name = match events.peek()?.0 {
			Node::Scalar { value, .. } => Some(&**value),
			_ => None,
		};
		let key = build::<P>(events, path)?;
		match map.entry(key) {
			Entry::Occupied(entry) => {
				let message = duplicate(entry.key());
				return Err(Error::message(message).at(mark, &path.to_string()));
			}
			Entry::Vacant(entry) => {
				let child = match name {
					Some(key) => Path::Map { parent: &path, key },
					None => Path::Unknown { parent: &path },
				};
				let value = build::<P>(events, child)?;
				entry.insert(value);
			}
		}
	}
	events.leave();
	events.read()?;
	Ok(Value::Mapping(map))
}

/// The message of a key that is already in its mapping, naming the key the way
/// the library in use does.
fn duplicate(key: &Value) -> String {
	let named = match key {
		Value::Null => "with null key".to_owned(),
		Value::Bool(value) => format!("with key `{value}`"),
		Value::Number(value) => format!("with key {value}"),
		Value::String(value) => format!("with key {value:?}"),
		_ => "in YAML map".to_owned(),
	};
	format!("duplicate entry {named}")
}

/// The type of a scalar, as its tag and style read it. A tag that names a
/// type must spell its value as that type, or the scalar is refused.
fn typed<'a, P: Policy>(
	value: &'a str,
	style: ScalarStyle,
	tag: Option<&Tag>,
) -> Result<Resolved<'a>, Error> {
	let Some(tag) = tag else {
		return Ok(if style == ScalarStyle::Plain {
			plain_with::<P>(value)
		} else {
			Resolved::String(value)
		});
	};
	if tag.is(b"tag:yaml.org,2002:bool") {
		return boolean(value)
			.map(Resolved::Bool)
			.ok_or_else(|| invalid(value, "a boolean"));
	}
	if tag.is(b"tag:yaml.org,2002:int") {
		return P::integer(value)
			.map(Resolved::Integer)
			.ok_or_else(|| invalid(value, "an integer"));
	}
	if tag.is(b"tag:yaml.org,2002:float") {
		return float(value)
			.map(Resolved::Float)
			.ok_or_else(|| invalid(value, "a float"));
	}
	if tag.is(b"tag:yaml.org,2002:null") {
		return if null(value) {
			Ok(Resolved::Null)
		} else {
			Err(invalid(value, "null"))
		};
	}
	// A tag with no usable name, such as one whose bytes are not UTF-8, is still
	// untyped when the scalar is plain.
	if style == ScalarStyle::Plain && tag.starts_with_bang() {
		return Ok(plain_with::<P>(value));
	}
	Ok(Resolved::String(value))
}

/// The error of a scalar that its type tag does not allow.
fn invalid(value: &str, expected: &str) -> Error {
	<Error as serde::de::Error>::invalid_value(Unexpected::Str(value), &expected)
}

/// The value of a typed scalar. An integer past 64 bits is refused here: the
/// shape of the value has no place for it.
fn value_of(resolved: Resolved<'_>) -> Result<Value, Error> {
	Ok(match resolved {
		Resolved::Null => Value::Null,
		Resolved::Bool(value) => Value::Bool(value),
		Resolved::Integer(Integer::Unsigned(value)) => Value::Number(Number::from(value)),
		Resolved::Integer(Integer::Signed(value)) => Value::Number(Number::from(value)),
		Resolved::Integer(Integer::Unsigned128(value)) => {
			return Err(wide(&format!("integer `{value}` as u128")));
		}
		Resolved::Integer(Integer::Signed128(value)) => {
			return Err(wide(&format!("integer `{value}` as i128")));
		}
		Resolved::Float(value) => Value::Number(Number::from(value)),
		Resolved::String(text) => Value::String(text.to_owned()),
	})
}

/// The error of an integer the value shape cannot hold.
fn wide(found: &str) -> Error {
	<Error as serde::de::Error>::invalid_type(Unexpected::Other(found), &"any YAML value")
}

/// A value under its tag, when the tag names one. `local_name` never returns an
/// empty name, so the tag constructor cannot panic here.
fn tagged(name: Option<String>, value: Value) -> Value {
	match name {
		Some(name) => Value::Tagged(Box::new(TaggedValue {
			tag: ValueTag::new(name),
			value,
		})),
		None => value,
	}
}

#[cfg(test)]
#[path = "tree_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "tree_cases_tests.rs"]
mod cases_tests;
