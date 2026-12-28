//! A [`Value`] as a serde deserializer, and the `Serialize` of the value types.
//! Follows `yaml_serde`'s `value/de.rs` and `value/ser.rs`; see `yaml/LICENSE-libyaml`.

use serde::de::value::StrDeserializer;
use serde::de::{
	DeserializeOwned, DeserializeSeed, EnumAccess, Expected, MapAccess, SeqAccess, Unexpected,
	VariantAccess, Visitor,
};
use serde::ser::{Serialize, SerializeMap, Serializer};
use serde::Deserialize;

use crate::error::{Error, Segment};
use crate::number::Number;
use crate::value::{IntoIter, Mapping, Tag, TaggedValue, Value};

/// The methods of the integer and float types. Each one reads a number, and
/// the number is handed to the visitor as the value of any YAML value would be.
macro_rules! number_methods {
	($lifetime:lifetime; $($method:ident)*) => {
		$(
			fn $method<V: Visitor<$lifetime>>(self, visitor: V) -> Result<V::Value, Error> {
				match untag(self) {
					Value::Number(number) => visit_number(number, visitor),
					other => Err(wrong(&other, &visitor)),
				}
			}
		)*
	};
}

impl Serialize for Value {
	fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
		match self {
			Value::Null => serializer.serialize_unit(),
			Value::Bool(value) => serializer.serialize_bool(*value),
			Value::Number(value) => value.serialize(serializer),
			Value::String(value) => serializer.serialize_str(value),
			Value::Sequence(value) => value.serialize(serializer),
			Value::Mapping(value) => value.serialize(serializer),
			Value::Tagged(value) => value.serialize(serializer),
		}
	}
}

impl serde::Serialize for Number {
	fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
		if let Some(value) = self.as_u64() {
			serializer.serialize_u64(value)
		} else if let Some(value) = self.as_i64() {
			serializer.serialize_i64(value)
		} else {
			serializer.serialize_f64(self.as_f64().unwrap_or(f64::NAN))
		}
	}
}

impl serde::Serialize for Mapping {
	fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
		let mut map = serializer.serialize_map(Some(self.len()))?;
		for (key, value) in self {
			map.serialize_entry(key, value)?;
		}
		map.end()
	}
}

impl serde::Serialize for TaggedValue {
	fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
		let mut map = serializer.serialize_map(Some(1))?;
		map.serialize_entry(&Name(&self.tag), &self.value)?;
		map.end()
	}
}

/// A tag written as its text, with its `!`.
struct Name<'a>(&'a Tag);

impl serde::Serialize for Name<'_> {
	fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
		serializer.collect_str(self.0)
	}
}

/// Reads any type out of `value`, as `yaml_serde::from_value` does.
pub fn from_value<T: DeserializeOwned>(value: Value) -> Result<T, Error> {
	T::deserialize(value)
}

impl<'de> serde::Deserializer<'de> for Value {
	type Error = Error;

	fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
		match self {
			Value::Null => visitor.visit_unit(),
			Value::Bool(value) => visitor.visit_bool(value),
			Value::Number(number) => visit_number(number, visitor),
			Value::String(value) => visitor.visit_string(value),
			Value::Sequence(items) => sequence(items, visitor),
			Value::Mapping(map) => mapping(map, visitor),
			Value::Tagged(tagged) => visitor.visit_enum(tagged_access(*tagged)),
		}
	}

	fn deserialize_bool<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
		match untag(self) {
			Value::Bool(value) => visitor.visit_bool(value),
			other => Err(wrong(&other, &visitor)),
		}
	}

	number_methods! { 'de;
		deserialize_i8 deserialize_i16 deserialize_i32 deserialize_i64 deserialize_i128
		deserialize_u8 deserialize_u16 deserialize_u32 deserialize_u64 deserialize_u128
		deserialize_f32 deserialize_f64
	}

	fn deserialize_char<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
		self.deserialize_string(visitor)
	}

	fn deserialize_str<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
		self.deserialize_string(visitor)
	}

	fn deserialize_string<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
		match untag(self) {
			Value::String(value) => visitor.visit_string(value),
			other => Err(wrong(&other, &visitor)),
		}
	}

	fn deserialize_bytes<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
		match untag(self) {
			Value::String(value) => visitor.visit_string(value),
			Value::Sequence(items) => sequence(items, visitor),
			other => Err(wrong(&other, &visitor)),
		}
	}

	fn deserialize_byte_buf<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
		self.deserialize_bytes(visitor)
	}

	fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
		match self {
			Value::Null => visitor.visit_none(),
			other => visitor.visit_some(other),
		}
	}

	fn deserialize_unit<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
		match self {
			Value::Null => visitor.visit_unit(),
			other => Err(wrong(&other, &visitor)),
		}
	}

	fn deserialize_unit_struct<V: Visitor<'de>>(
		self,
		_name: &'static str,
		visitor: V,
	) -> Result<V::Value, Error> {
		self.deserialize_unit(visitor)
	}

	fn deserialize_newtype_struct<V: Visitor<'de>>(
		self,
		_name: &'static str,
		visitor: V,
	) -> Result<V::Value, Error> {
		visitor.visit_newtype_struct(self)
	}

	fn deserialize_seq<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
		match untag(self) {
			Value::Sequence(items) => sequence(items, visitor),
			Value::Null => sequence(Vec::new(), visitor),
			other => Err(wrong(&other, &visitor)),
		}
	}

	fn deserialize_tuple<V: Visitor<'de>>(
		self,
		_len: usize,
		visitor: V,
	) -> Result<V::Value, Error> {
		self.deserialize_seq(visitor)
	}

	fn deserialize_tuple_struct<V: Visitor<'de>>(
		self,
		_name: &'static str,
		_len: usize,
		visitor: V,
	) -> Result<V::Value, Error> {
		self.deserialize_seq(visitor)
	}

	fn deserialize_map<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
		match untag(self) {
			Value::Mapping(map) => mapping(map, visitor),
			Value::Null => mapping(Mapping::new(), visitor),
			other => Err(wrong(&other, &visitor)),
		}
	}

	fn deserialize_struct<V: Visitor<'de>>(
		self,
		_name: &'static str,
		_fields: &'static [&'static str],
		visitor: V,
	) -> Result<V::Value, Error> {
		self.deserialize_map(visitor)
	}

	fn deserialize_enum<V: Visitor<'de>>(
		self,
		_name: &'static str,
		_variants: &'static [&'static str],
		visitor: V,
	) -> Result<V::Value, Error> {
		match self {
			Value::Tagged(tagged) => visitor.visit_enum(tagged_access(*tagged)),
			Value::String(variant) => visitor.visit_enum(Enum {
				variant,
				content: None,
			}),
			other => Err(refuse(unexpected(&other), &"a Value::Tagged enum")),
		}
	}

	fn deserialize_identifier<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
		self.deserialize_string(visitor)
	}

	fn deserialize_ignored_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
		visitor.visit_unit()
	}
}

/// A borrowed value reads the same as an owned one. The copy is made once,
/// at the top, so the document stays whole for the caller after the read.
macro_rules! borrowed_methods {
	($($method:ident)*) => {
		$(
			fn $method<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
				self.clone().$method(visitor)
			}
		)*
	};
}

impl<'de> serde::Deserializer<'de> for &'de Value {
	type Error = Error;

	borrowed_methods! {
		deserialize_any deserialize_bool deserialize_char deserialize_str
		deserialize_string deserialize_bytes deserialize_byte_buf
		deserialize_option deserialize_unit deserialize_seq deserialize_map
		deserialize_identifier deserialize_ignored_any
	}

	fn deserialize_unit_struct<V: Visitor<'de>>(
		self,
		name: &'static str,
		visitor: V,
	) -> Result<V::Value, Error> {
		self.clone().deserialize_unit_struct(name, visitor)
	}

	fn deserialize_newtype_struct<V: Visitor<'de>>(
		self,
		name: &'static str,
		visitor: V,
	) -> Result<V::Value, Error> {
		self.clone().deserialize_newtype_struct(name, visitor)
	}

	fn deserialize_tuple<V: Visitor<'de>>(self, len: usize, visitor: V) -> Result<V::Value, Error> {
		self.clone().deserialize_tuple(len, visitor)
	}

	fn deserialize_tuple_struct<V: Visitor<'de>>(
		self,
		name: &'static str,
		len: usize,
		visitor: V,
	) -> Result<V::Value, Error> {
		self.clone().deserialize_tuple_struct(name, len, visitor)
	}

	fn deserialize_struct<V: Visitor<'de>>(
		self,
		name: &'static str,
		fields: &'static [&'static str],
		visitor: V,
	) -> Result<V::Value, Error> {
		self.clone().deserialize_struct(name, fields, visitor)
	}

	fn deserialize_enum<V: Visitor<'de>>(
		self,
		name: &'static str,
		variants: &'static [&'static str],
		visitor: V,
	) -> Result<V::Value, Error> {
		self.clone().deserialize_enum(name, variants, visitor)
	}

	fn deserialize_i8<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
		self.clone().deserialize_i8(visitor)
	}

	fn deserialize_i16<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
		self.clone().deserialize_i16(visitor)
	}

	fn deserialize_i32<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
		self.clone().deserialize_i32(visitor)
	}

	fn deserialize_i64<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
		self.clone().deserialize_i64(visitor)
	}

	fn deserialize_u8<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
		self.clone().deserialize_u8(visitor)
	}

	fn deserialize_u16<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
		self.clone().deserialize_u16(visitor)
	}

	fn deserialize_u32<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
		self.clone().deserialize_u32(visitor)
	}

	fn deserialize_u64<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
		self.clone().deserialize_u64(visitor)
	}

	fn deserialize_f32<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
		self.clone().deserialize_f32(visitor)
	}

	fn deserialize_f64<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
		self.clone().deserialize_f64(visitor)
	}
}

/// The number to the visitor: an unsigned integer, then a signed one, then a
/// float. A number that is neither is a NaN, which the value cannot hold.
fn visit_number<'de, V: Visitor<'de>>(number: Number, visitor: V) -> Result<V::Value, Error> {
	if let Some(value) = number.as_u64() {
		visitor.visit_u64(value)
	} else if let Some(value) = number.as_i64() {
		visitor.visit_i64(value)
	} else {
		visitor.visit_f64(number.as_f64().unwrap_or(f64::NAN))
	}
}

/// The value without its tags.
fn untag(mut value: Value) -> Value {
	while let Value::Tagged(tagged) = value {
		value = tagged.value;
	}
	value
}

/// The shape of a value, as an error names it.
fn unexpected(value: &Value) -> Unexpected<'_> {
	match value {
		Value::Null => Unexpected::Unit,
		Value::Bool(value) => Unexpected::Bool(*value),
		Value::Number(number) => {
			if let Some(value) = number.as_u64() {
				Unexpected::Unsigned(value)
			} else if let Some(value) = number.as_i64() {
				Unexpected::Signed(value)
			} else {
				Unexpected::Float(number.as_f64().unwrap_or(f64::NAN))
			}
		}
		Value::String(value) => Unexpected::Str(value),
		Value::Sequence(_) => Unexpected::Seq,
		Value::Mapping(_) => Unexpected::Map,
		Value::Tagged(_) => Unexpected::Enum,
	}
}

/// The error of a value the visitor does not take.
fn wrong(value: &Value, expected: &dyn Expected) -> Error {
	refuse(unexpected(value), expected)
}

fn refuse(found: Unexpected<'_>, expected: &dyn Expected) -> Error {
	<Error as serde::de::Error>::invalid_type(found, expected)
}

/// The elements of a sequence to the visitor. Every element must be taken.
fn sequence<'de, V: Visitor<'de>>(items: Vec<Value>, visitor: V) -> Result<V::Value, Error> {
	let len = items.len();
	let mut access = Items {
		items: items.into_iter(),
		next: 0,
	};
	let out = visitor.visit_seq(&mut access)?;
	if access.items.len() == 0 {
		Ok(out)
	} else {
		Err(<Error as serde::de::Error>::invalid_length(
			len,
			&"fewer elements in sequence",
		))
	}
}

/// The entries of a mapping to the visitor. Every entry must be taken.
fn mapping<'de, V: Visitor<'de>>(map: Mapping, visitor: V) -> Result<V::Value, Error> {
	let len = map.len();
	let mut access = Entries {
		iter: map.into_iter(),
		entry: None,
	};
	let out = visitor.visit_map(&mut access)?;
	if access.iter.len() == 0 {
		Ok(out)
	} else {
		Err(<Error as serde::de::Error>::invalid_length(
			len,
			&"fewer elements in map",
		))
	}
}

/// The access of a tagged value: the tag names the variant, the value is its
/// content.
fn tagged_access(tagged: TaggedValue) -> Enum {
	Enum {
		variant: variant_name(&tagged.tag),
		content: Some(tagged.value),
	}
}

/// The tag's text without its first `!`.
fn variant_name(tag: &Tag) -> String {
	let text = tag.to_string();
	text.get(1..).unwrap_or_default().to_owned()
}

/// The elements of a sequence, read one at a time. An element that fails
/// gets its index added to the path of the error.
struct Items {
	items: std::vec::IntoIter<Value>,
	next: usize,
}

impl<'de> SeqAccess<'de> for Items {
	type Error = Error;

	fn next_element_seed<T: DeserializeSeed<'de>>(
		&mut self,
		seed: T,
	) -> Result<Option<T::Value>, Error> {
		let index = self.next;
		self.next = self.next.saturating_add(1);
		self.items
			.next()
			.map(|value| {
				seed.deserialize(value)
					.map_err(|error| error.within(Segment::Index(index)))
			})
			.transpose()
	}

	fn size_hint(&self) -> Option<usize> {
		Some(self.items.len())
	}
}

/// The entries of a mapping, read one at a time. A key is read before its
/// value, and the value waits in `entry` with its key until then. A value
/// that fails gets its key added to the path of the error.
struct Entries {
	iter: IntoIter,
	entry: Option<(Segment, Value)>,
}

impl<'de> MapAccess<'de> for Entries {
	type Error = Error;

	fn next_key_seed<K: DeserializeSeed<'de>>(
		&mut self,
		seed: K,
	) -> Result<Option<K::Value>, Error> {
		match self.iter.next() {
			Some((key, value)) => {
				let segment = match &key {
					Value::String(text) => Segment::Key(text.clone()),
					_ => Segment::Unknown,
				};
				self.entry = Some((segment, value));
				seed.deserialize(key).map(Some)
			}
			None => Ok(None),
		}
	}

	fn next_value_seed<V: DeserializeSeed<'de>>(&mut self, seed: V) -> Result<V::Value, Error> {
		match self.entry.take() {
			Some((segment, value)) => seed
				.deserialize(value)
				.map_err(|error| error.within(segment)),
			None => Err(Error::value("visit_value called before visit_key", None)),
		}
	}

	fn size_hint(&self) -> Option<usize> {
		Some(self.iter.len())
	}
}

/// A value read as an enum: the variant's name and the content under it.
struct Enum {
	variant: String,
	content: Option<Value>,
}

impl<'de> EnumAccess<'de> for Enum {
	type Error = Error;
	type Variant = Content;

	fn variant_seed<V: DeserializeSeed<'de>>(self, seed: V) -> Result<(V::Value, Content), Error> {
		let name = StrDeserializer::<Error>::new(&self.variant);
		let value = seed.deserialize(name)?;
		Ok((value, Content(self.content)))
	}
}

/// The content of a variant: nothing for a unit variant, or a value.
struct Content(Option<Value>);

impl<'de> VariantAccess<'de> for Content {
	type Error = Error;

	fn unit_variant(self) -> Result<(), Error> {
		match self.0 {
			Some(value) => <()>::deserialize(value),
			None => Ok(()),
		}
	}

	fn newtype_variant_seed<T: DeserializeSeed<'de>>(self, seed: T) -> Result<T::Value, Error> {
		match self.0 {
			Some(value) => seed.deserialize(value),
			None => Err(refuse(Unexpected::UnitVariant, &"newtype variant")),
		}
	}

	fn tuple_variant<V: Visitor<'de>>(self, _len: usize, visitor: V) -> Result<V::Value, Error> {
		match self.0 {
			Some(Value::Sequence(items)) if items.is_empty() => visitor.visit_unit(),
			Some(Value::Sequence(items)) => sequence(items, visitor),
			Some(other) => Err(wrong(&other, &"tuple variant")),
			None => Err(refuse(Unexpected::UnitVariant, &"tuple variant")),
		}
	}

	fn struct_variant<V: Visitor<'de>>(
		self,
		_fields: &'static [&'static str],
		visitor: V,
	) -> Result<V::Value, Error> {
		match self.0 {
			Some(Value::Mapping(map)) => visitor.visit_map(Entries {
				iter: map.into_iter(),
				entry: None,
			}),
			Some(other) => Err(wrong(&other, &"struct variant")),
			None => Err(refuse(Unexpected::UnitVariant, &"struct variant")),
		}
	}
}

#[cfg(test)]
#[path = "value_tests.rs"]
mod tests;
