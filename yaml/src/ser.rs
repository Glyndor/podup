//! Building a [`Value`] from anything that serializes. Follows `yaml_serde`'s
//! `value/ser.rs`; see `yaml/LICENSE-libyaml`.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects, clippy::expect_used))]

use std::fmt::{self, Write};
use std::mem;

use serde::ser::{self, Impossible, Serialize};

use crate::error::Error;
use crate::number::Number;
use crate::value::{Mapping, Sequence, Tag, TaggedValue, Value};

pub(crate) const EMPTY_TAG: &str = "empty YAML tag is not allowed";
pub(crate) const DISPLAY_FAILED: &str = "a Display implementation returned an error unexpectedly";
const NO_KEY: &str = "serialize_value called before serialize_key";

/// Builds a [`Value`] from any `Serialize` type, as `yaml_serde::to_value` does.
pub fn to_value<T: Serialize>(value: T) -> Result<Value, Error> {
	value.serialize(Serializer)
}

/// The serializer whose output is a [`Value`].
pub struct Serializer;

macro_rules! number {
	($($method:ident($kind:ty))*) => {$(
		fn $method(self, value: $kind) -> Result<Value, Error> {
			Ok(Value::Number(Number::from(value)))
		}
	)*};
}

impl ser::Serializer for Serializer {
	type Ok = Value;
	type Error = Error;

	type SerializeSeq = SerializeArray;
	type SerializeTuple = SerializeArray;
	type SerializeTupleStruct = SerializeArray;
	type SerializeTupleVariant = SerializeTupleVariant;
	type SerializeMap = SerializeMap;
	type SerializeStruct = SerializeStruct;
	type SerializeStructVariant = SerializeStructVariant;

	fn serialize_bool(self, value: bool) -> Result<Value, Error> {
		Ok(Value::Bool(value))
	}

	number! {
		serialize_i8(i8) serialize_i16(i16) serialize_i32(i32) serialize_i64(i64) serialize_u8(u8)
		serialize_u16(u16) serialize_u32(u32) serialize_u64(u64) serialize_f32(f32) serialize_f64(f64)
	}

	// Integers past 64 bits have no YAML number; they are written as their digits.
	fn serialize_i128(self, value: i128) -> Result<Value, Error> {
		if let Ok(value) = u64::try_from(value) {
			Ok(Value::Number(Number::from(value)))
		} else if let Ok(value) = i64::try_from(value) {
			Ok(Value::Number(Number::from(value)))
		} else {
			Ok(Value::String(value.to_string()))
		}
	}

	fn serialize_u128(self, value: u128) -> Result<Value, Error> {
		match u64::try_from(value) {
			Ok(value) => Ok(Value::Number(Number::from(value))),
			Err(_) => Ok(Value::String(value.to_string())),
		}
	}

	fn serialize_char(self, value: char) -> Result<Value, Error> {
		Ok(Value::String(value.to_string()))
	}

	// A `Display` that fails is an error, not the panic of `to_string`.
	fn collect_str<T>(self, value: &T) -> Result<Value, Error>
	where
		T: ?Sized + fmt::Display,
	{
		let mut text = String::new();
		write!(&mut text, "{value}").map_err(|_| Error::message(DISPLAY_FAILED.to_owned()))?;
		Ok(Value::String(text))
	}

	fn serialize_str(self, value: &str) -> Result<Value, Error> {
		Ok(Value::String(value.to_owned()))
	}

	fn serialize_bytes(self, value: &[u8]) -> Result<Value, Error> {
		let bytes = value
			.iter()
			.map(|&byte| Value::Number(Number::from(byte)))
			.collect();
		Ok(Value::Sequence(bytes))
	}

	fn serialize_unit(self) -> Result<Value, Error> {
		Ok(Value::Null)
	}

	fn serialize_unit_struct(self, _name: &'static str) -> Result<Value, Error> {
		Ok(Value::Null)
	}

	fn serialize_unit_variant(
		self,
		_name: &'static str,
		_index: u32,
		variant: &'static str,
	) -> Result<Value, Error> {
		Ok(Value::String(variant.to_owned()))
	}

	fn serialize_newtype_struct<T>(self, _name: &'static str, value: &T) -> Result<Value, Error>
	where
		T: ?Sized + Serialize,
	{
		value.serialize(self)
	}

	fn serialize_newtype_variant<T>(
		self,
		_name: &'static str,
		_index: u32,
		variant: &'static str,
		value: &T,
	) -> Result<Value, Error>
	where
		T: ?Sized + Serialize,
	{
		if variant.is_empty() {
			return Err(Error::value(EMPTY_TAG, None));
		}
		Ok(Value::Tagged(Box::new(TaggedValue {
			tag: Tag::new(variant),
			value: to_value(value)?,
		})))
	}

	fn serialize_none(self) -> Result<Value, Error> {
		Ok(Value::Null)
	}

	fn serialize_some<T>(self, value: &T) -> Result<Value, Error>
	where
		T: ?Sized + Serialize,
	{
		value.serialize(self)
	}

	fn serialize_seq(self, len: Option<usize>) -> Result<SerializeArray, Error> {
		Ok(SerializeArray {
			sequence: Sequence::with_capacity(len.unwrap_or(0)),
		})
	}

	fn serialize_tuple(self, len: usize) -> Result<SerializeArray, Error> {
		self.serialize_seq(Some(len))
	}

	fn serialize_tuple_struct(
		self,
		_name: &'static str,
		len: usize,
	) -> Result<SerializeArray, Error> {
		self.serialize_seq(Some(len))
	}

	fn serialize_tuple_variant(
		self,
		_name: &'static str,
		_index: u32,
		variant: &'static str,
		len: usize,
	) -> Result<SerializeTupleVariant, Error> {
		if variant.is_empty() {
			return Err(Error::value(EMPTY_TAG, None));
		}
		Ok(SerializeTupleVariant {
			tag: variant,
			sequence: Sequence::with_capacity(len),
		})
	}

	fn serialize_map(self, len: Option<usize>) -> Result<SerializeMap, Error> {
		if len == Some(1) {
			Ok(SerializeMap::CheckForTag)
		} else {
			Ok(SerializeMap::Untagged {
				mapping: Mapping::new(),
				next_key: None,
			})
		}
	}

	fn serialize_struct(self, _name: &'static str, _len: usize) -> Result<SerializeStruct, Error> {
		Ok(SerializeStruct {
			mapping: Mapping::new(),
		})
	}

	fn serialize_struct_variant(
		self,
		_name: &'static str,
		_index: u32,
		variant: &'static str,
		_len: usize,
	) -> Result<SerializeStructVariant, Error> {
		if variant.is_empty() {
			return Err(Error::value(EMPTY_TAG, None));
		}
		Ok(SerializeStructVariant {
			tag: variant,
			mapping: Mapping::new(),
		})
	}
}

/// A sequence, a tuple or a tuple struct under construction.
pub struct SerializeArray {
	sequence: Sequence,
}

impl ser::SerializeSeq for SerializeArray {
	type Ok = Value;
	type Error = Error;

	fn serialize_element<T>(&mut self, element: &T) -> Result<(), Error>
	where
		T: ?Sized + Serialize,
	{
		self.sequence.push(to_value(element)?);
		Ok(())
	}

	fn end(self) -> Result<Value, Error> {
		Ok(Value::Sequence(self.sequence))
	}
}

impl ser::SerializeTuple for SerializeArray {
	type Ok = Value;
	type Error = Error;

	fn serialize_element<T>(&mut self, element: &T) -> Result<(), Error>
	where
		T: ?Sized + Serialize,
	{
		ser::SerializeSeq::serialize_element(self, element)
	}

	fn end(self) -> Result<Value, Error> {
		ser::SerializeSeq::end(self)
	}
}

impl ser::SerializeTupleStruct for SerializeArray {
	type Ok = Value;
	type Error = Error;

	fn serialize_field<T>(&mut self, value: &T) -> Result<(), Error>
	where
		T: ?Sized + Serialize,
	{
		ser::SerializeSeq::serialize_element(self, value)
	}

	fn end(self) -> Result<Value, Error> {
		ser::SerializeSeq::end(self)
	}
}

/// A tuple variant under construction; it ends as a tagged sequence.
pub struct SerializeTupleVariant {
	tag: &'static str,
	sequence: Sequence,
}

impl ser::SerializeTupleVariant for SerializeTupleVariant {
	type Ok = Value;
	type Error = Error;

	fn serialize_field<T>(&mut self, value: &T) -> Result<(), Error>
	where
		T: ?Sized + Serialize,
	{
		self.sequence.push(to_value(value)?);
		Ok(())
	}

	fn end(self) -> Result<Value, Error> {
		Ok(Value::Tagged(Box::new(TaggedValue {
			tag: Tag::new(self.tag),
			value: Value::Sequence(self.sequence),
		})))
	}
}

/// A map under construction. A map of one entry may be a tag and its value:
/// `CheckForTag` waits for the first key to say whether it is one.
pub enum SerializeMap {
	/// A map of one entry, before its key has been read.
	CheckForTag,
	/// A map whose only key was a tag; the value is kept until a second entry
	/// shows that the map is not a tagged value.
	Tagged(TaggedValue),
	/// An ordinary mapping. `next_key` holds a key whose value has not come yet.
	Untagged {
		/// The entries so far.
		mapping: Mapping,
		/// The key given to `serialize_key`, waiting for its value.
		next_key: Option<Value>,
	},
}

/// The mapping a tagged value becomes once a second entry is added: its tag
/// is the first key, and its value the first value.
fn tag_entry(tagged: &mut TaggedValue) -> Mapping {
	let mut mapping = Mapping::new();
	mapping.insert(
		Value::String(tagged.tag.to_string()),
		mem::take(&mut tagged.value),
	);
	mapping
}

/// A mapping of one entry, whose value is serialized here.
fn single<T: ?Sized + Serialize>(key: Value, value: &T) -> Result<Mapping, Error> {
	let mut mapping = Mapping::new();
	mapping.insert(key, to_value(value)?);
	Ok(mapping)
}

impl ser::SerializeMap for SerializeMap {
	type Ok = Value;
	type Error = Error;

	fn serialize_key<T>(&mut self, key: &T) -> Result<(), Error>
	where
		T: ?Sized + Serialize,
	{
		let key = to_value(key)?;
		match self {
			SerializeMap::CheckForTag => {
				*self = SerializeMap::Untagged {
					mapping: Mapping::new(),
					next_key: Some(key),
				};
			}
			SerializeMap::Tagged(tagged) => {
				let mapping = tag_entry(tagged);
				*self = SerializeMap::Untagged {
					mapping,
					next_key: Some(key),
				};
			}
			SerializeMap::Untagged { next_key, .. } => *next_key = Some(key),
		}
		Ok(())
	}

	fn serialize_value<T>(&mut self, value: &T) -> Result<(), Error>
	where
		T: ?Sized + Serialize,
	{
		match self {
			SerializeMap::Untagged { mapping, next_key } => {
				let key = next_key.take().ok_or_else(|| Error::value(NO_KEY, None))?;
				mapping.insert(key, to_value(value)?);
				Ok(())
			}
			SerializeMap::CheckForTag | SerializeMap::Tagged(_) => Err(Error::value(NO_KEY, None)),
		}
	}

	fn serialize_entry<K, V>(&mut self, key: &K, value: &V) -> Result<(), Error>
	where
		K: ?Sized + Serialize,
		V: ?Sized + Serialize,
	{
		match self {
			SerializeMap::CheckForTag => {
				*self = match key.serialize(Direct) {
					Ok(Key::Tag(tag)) => SerializeMap::Tagged(TaggedValue {
						tag: Tag::new(tag),
						value: to_value(value)?,
					}),
					Ok(Key::Plain(text)) => SerializeMap::Untagged {
						mapping: single(Value::String(text), value)?,
						next_key: None,
					},
					Err(_) => SerializeMap::Untagged {
						mapping: single(to_value(key)?, value)?,
						next_key: None,
					},
				};
			}
			SerializeMap::Tagged(tagged) => {
				let mut mapping = tag_entry(tagged);
				mapping.insert(to_value(key)?, to_value(value)?);
				*self = SerializeMap::Untagged {
					mapping,
					next_key: None,
				};
			}
			SerializeMap::Untagged { mapping, .. } => {
				mapping.insert(to_value(key)?, to_value(value)?);
			}
		}
		Ok(())
	}

	fn end(self) -> Result<Value, Error> {
		Ok(match self {
			SerializeMap::CheckForTag => Value::Mapping(Mapping::new()),
			SerializeMap::Tagged(tagged) => Value::Tagged(Box::new(tagged)),
			SerializeMap::Untagged { mapping, .. } => Value::Mapping(mapping),
		})
	}
}

/// A struct under construction; it ends as a mapping of its field names.
pub struct SerializeStruct {
	mapping: Mapping,
}

impl ser::SerializeStruct for SerializeStruct {
	type Ok = Value;
	type Error = Error;

	fn serialize_field<T>(&mut self, key: &'static str, value: &T) -> Result<(), Error>
	where
		T: ?Sized + Serialize,
	{
		self.mapping.insert(to_value(key)?, to_value(value)?);
		Ok(())
	}

	fn end(self) -> Result<Value, Error> {
		Ok(Value::Mapping(self.mapping))
	}
}

/// A struct variant under construction; it ends as a mapping behind its tag.
pub struct SerializeStructVariant {
	tag: &'static str,
	mapping: Mapping,
}

impl ser::SerializeStructVariant for SerializeStructVariant {
	type Ok = Value;
	type Error = Error;

	fn serialize_field<T>(&mut self, field: &'static str, value: &T) -> Result<(), Error>
	where
		T: ?Sized + Serialize,
	{
		self.mapping.insert(to_value(field)?, to_value(value)?);
		Ok(())
	}

	fn end(self) -> Result<Value, Error> {
		Ok(Value::Tagged(Box::new(TaggedValue {
			tag: Tag::new(self.tag),
			value: Value::Mapping(self.mapping),
		})))
	}
}

/// What a map key says about itself when it writes itself with `collect_str`:
/// a tag such as `!reset`, or plain text.
enum Key {
	Tag(String),
	Plain(String),
}

/// The error of a key that does not write itself with `collect_str`. The
/// caller then builds the key with `to_value`, so the text is not read here.
fn not_written() -> Error {
	Error::value("not written through collect_str", None)
}

/// Reads a map key from the text it writes. Every method other than
/// `collect_str` refuses, so that the key is built by `to_value` instead.
struct Direct;

macro_rules! refuse {
	($($method:ident($($arg:ident: $ty:ty),*) -> $ret:ty;)*) => {$(
		fn $method(self $(, $arg: $ty)*) -> $ret {
			$(let _ = $arg;)*
			Err(not_written())
		}
	)*};
}

/// The same refusal for the methods that take a type parameter.
macro_rules! refuse_generic {
	($($method:ident<$g:ident>($($arg:ident: $ty:ty),*);)*) => {$(
		fn $method<$g: ?Sized + Serialize>(self $(, $arg: $ty)*) -> Result<Key, Error> {
			$(let _ = $arg;)*
			Err(not_written())
		}
	)*};
}

impl ser::Serializer for Direct {
	type Ok = Key;
	type Error = Error;

	type SerializeSeq = Impossible<Key, Error>;
	type SerializeTuple = Impossible<Key, Error>;
	type SerializeTupleStruct = Impossible<Key, Error>;
	type SerializeTupleVariant = Impossible<Key, Error>;
	type SerializeMap = Impossible<Key, Error>;
	type SerializeStruct = Impossible<Key, Error>;
	type SerializeStructVariant = Impossible<Key, Error>;

	refuse! {
		serialize_bool(v: bool) -> Result<Key, Error>; serialize_i8(v: i8) -> Result<Key, Error>;
		serialize_i16(v: i16) -> Result<Key, Error>; serialize_i32(v: i32) -> Result<Key, Error>;
		serialize_i64(v: i64) -> Result<Key, Error>; serialize_i128(v: i128) -> Result<Key, Error>;
		serialize_u8(v: u8) -> Result<Key, Error>; serialize_u16(v: u16) -> Result<Key, Error>;
		serialize_u32(v: u32) -> Result<Key, Error>; serialize_u64(v: u64) -> Result<Key, Error>;
		serialize_u128(v: u128) -> Result<Key, Error>; serialize_f32(v: f32) -> Result<Key, Error>;
		serialize_f64(v: f64) -> Result<Key, Error>; serialize_char(v: char) -> Result<Key, Error>;
		serialize_str(v: &str) -> Result<Key, Error>; serialize_bytes(v: &[u8]) -> Result<Key, Error>;
		serialize_unit() -> Result<Key, Error>; serialize_unit_struct(name: &'static str) -> Result<Key, Error>;
		serialize_unit_variant(name: &'static str, index: u32, variant: &'static str) -> Result<Key, Error>;
		serialize_none() -> Result<Key, Error>;
		serialize_seq(len: Option<usize>) -> Result<Impossible<Key, Error>, Error>;
		serialize_tuple(len: usize) -> Result<Impossible<Key, Error>, Error>;
		serialize_tuple_struct(name: &'static str, len: usize) -> Result<Impossible<Key, Error>, Error>;
		serialize_tuple_variant(name: &'static str, index: u32, variant: &'static str, len: usize) -> Result<Impossible<Key, Error>, Error>;
		serialize_map(len: Option<usize>) -> Result<Impossible<Key, Error>, Error>;
		serialize_struct(name: &'static str, len: usize) -> Result<Impossible<Key, Error>, Error>;
		serialize_struct_variant(name: &'static str, index: u32, variant: &'static str, len: usize) -> Result<Impossible<Key, Error>, Error>;
	}

	refuse_generic! {
		serialize_newtype_struct<T>(name: &'static str, value: &T);
		serialize_some<T>(value: &T);
		serialize_newtype_variant<T>(name: &'static str, index: u32, variant: &'static str, value: &T);
	}

	fn collect_str<T>(self, value: &T) -> Result<Key, Error>
	where
		T: ?Sized + fmt::Display,
	{
		let mut fragments = Fragments::default();
		write!(&mut fragments, "{value}").map_err(|_| Error::message(DISPLAY_FAILED.to_owned()))?;
		// A key of exactly two fragments, the first a lone "!", is a tag such as
		// `!reset`. Three or more fragments that begin with a lone "!" are an
		// ordinary key without that bang, as the library in use writes them.
		if fragments.bang_first && fragments.count == 2 {
			if let Some(tag) = fragments.text.strip_prefix('!') {
				return Ok(Key::Tag(tag.to_owned()));
			}
		}
		if fragments.bang_first && fragments.count > 2 {
			if let Some(text) = fragments.text.strip_prefix('!') {
				return Ok(Key::Plain(text.to_owned()));
			}
		}
		Ok(Key::Plain(fragments.text))
	}
}

/// The text a key writes, with how many non-empty pieces it came in and
/// whether the first one was a lone `!`.
#[derive(Default)]
struct Fragments {
	text: String,
	count: usize,
	bang_first: bool,
}

impl Write for Fragments {
	fn write_str(&mut self, piece: &str) -> fmt::Result {
		if piece.is_empty() {
			return Ok(());
		}
		if self.count == 0 {
			self.bang_first = piece == "!";
		}
		self.count = self.count.saturating_add(1);
		self.text.push_str(piece);
		Ok(())
	}
}

#[cfg(test)]
#[path = "ser_tests.rs"]
mod tests;
