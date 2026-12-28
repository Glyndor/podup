//! The typed requests of a node: each `deserialize_*` reads the node the way
//! `yaml_serde` reads it for the same request. Follows `yaml_serde`'s
//! `impl ... for &mut DeserializerFromEvents`; see `yaml/LICENSE-libyaml`.

use std::fmt;

use serde::de::{
	DeserializeSeed, EnumAccess, Error as _, Expected, Unexpected, VariantAccess, Visitor,
};
use serde::Deserializer;

use super::node::{Entries, Items, NodeDe, Variant};
use super::path::Path;
use crate::document::Node;
use crate::error::{Error, Mark, END_OF_STREAM};
use crate::parser::Tag;
use crate::policy::Policy;
use crate::resolve::{boolean, float, null, Integer};
use crate::scanner::ScalarStyle;

const BYTES_UNSUPPORTED: &str =
	"serialization and deserialization of bytes in YAML is not implemented";
const BOOL: &[u8] = b"tag:yaml.org,2002:bool";
const INT: &[u8] = b"tag:yaml.org,2002:int";
const FLOAT: &[u8] = b"tag:yaml.org,2002:float";
const NULL: &[u8] = b"tag:yaml.org,2002:null";
/// What an enum expected of a collection that has no tag to read.
const TAGGED: &str = "a YAML tag starting with '!'";

/// A request for an integer type: the node's text, read as an integer, then
/// converted to the requested type when it fits.
macro_rules! integer_method {
	($method:ident, $visit:ident, $convert:expr) => {
		fn $method<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
			let tagged_already = self.in_enum.is_some();
			let (node, mark) = self.take()?;
			let path = self.path;
			marked(
				match node {
					Node::Alias(id) => self.jump(*id, |de| de.$method(visitor)),
					_ => match readable(node, INT, tagged_already)
						.and_then(P::integer)
						.and_then($convert)
					{
						Some(value) => visitor.$visit(value),
						None => Err(invalid_type::<P>(node, &visitor)),
					},
				},
				mark,
				&path,
			)
		}
	};
}

impl<'de, P: Policy> Deserializer<'de> for &mut NodeDe<'_, '_, P> {
	type Error = Error;

	fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
		self.any(visitor)
	}

	fn deserialize_ignored_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
		self.in_enum = None;
		self.events.ignore_any()?;
		visitor.visit_unit()
	}

	fn deserialize_bool<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
		let tagged_already = self.in_enum.is_some();
		let (node, mark) = self.take()?;
		let path = self.path;
		marked(
			match node {
				Node::Alias(id) => self.jump(*id, |de| de.deserialize_bool(visitor)),
				_ => match readable(node, BOOL, tagged_already).and_then(boolean) {
					Some(value) => visitor.visit_bool(value),
					None => Err(invalid_type::<P>(node, &visitor)),
				},
			},
			mark,
			&path,
		)
	}

	integer_method!(
		deserialize_i64,
		visit_i64,
		|integer: Integer| match integer {
			Integer::Unsigned(n) => i64::try_from(n).ok(),
			Integer::Signed(n) => Some(n),
			_ => None,
		}
	);

	integer_method!(
		deserialize_u64,
		visit_u64,
		|integer: Integer| match integer {
			Integer::Unsigned(n) => Some(n),
			_ => None,
		}
	);

	integer_method!(
		deserialize_i128,
		visit_i128,
		|integer: Integer| match integer {
			Integer::Unsigned(n) => Some(i128::from(n)),
			Integer::Signed(n) => Some(i128::from(n)),
			Integer::Unsigned128(n) => i128::try_from(n).ok(),
			Integer::Signed128(n) => Some(n),
		}
	);

	integer_method!(
		deserialize_u128,
		visit_u128,
		|integer: Integer| match integer {
			Integer::Unsigned(n) => Some(u128::from(n)),
			Integer::Unsigned128(n) => Some(n),
			_ => None,
		}
	);

	fn deserialize_i8<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
		self.deserialize_i64(visitor)
	}

	fn deserialize_i16<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
		self.deserialize_i64(visitor)
	}

	fn deserialize_i32<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
		self.deserialize_i64(visitor)
	}

	fn deserialize_u8<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
		self.deserialize_u64(visitor)
	}

	fn deserialize_u16<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
		self.deserialize_u64(visitor)
	}

	fn deserialize_u32<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
		self.deserialize_u64(visitor)
	}

	fn deserialize_f64<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
		let tagged_already = self.in_enum.is_some();
		let (node, mark) = self.take()?;
		let path = self.path;
		marked(
			match node {
				Node::Alias(id) => self.jump(*id, |de| de.deserialize_f64(visitor)),
				_ => match readable(node, FLOAT, tagged_already).and_then(float) {
					Some(value) => visitor.visit_f64(value),
					None => Err(invalid_type::<P>(node, &visitor)),
				},
			},
			mark,
			&path,
		)
	}

	fn deserialize_f32<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
		self.deserialize_f64(visitor)
	}

	fn deserialize_char<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
		self.deserialize_str(visitor)
	}

	fn deserialize_str<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
		let (node, mark) = self.take()?;
		let path = self.path;
		marked(
			match node {
				Node::Scalar { value, .. } => visitor.visit_str(value),
				Node::Alias(id) => self.jump(*id, |de| de.deserialize_str(visitor)),
				other => Err(invalid_type::<P>(other, &visitor)),
			},
			mark,
			&path,
		)
	}

	fn deserialize_string<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
		self.deserialize_str(visitor)
	}

	fn deserialize_bytes<V: Visitor<'de>>(self, _visitor: V) -> Result<V::Value, Error> {
		Err(Error::value(BYTES_UNSUPPORTED, None))
	}

	fn deserialize_byte_buf<V: Visitor<'de>>(self, _visitor: V) -> Result<V::Value, Error> {
		Err(Error::value(BYTES_UNSUPPORTED, None))
	}

	fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
		let tagged_already = self.in_enum.is_some();
		let (node, _) = self.events.peek()?;
		let some = match node {
			Node::Alias(id) => {
				let id = *id;
				self.take()?;
				return self.jump(id, |de| de.deserialize_option(visitor));
			}
			Node::Scalar { tag, value, style } => {
				some_scalar(tag.as_deref(), value, *style, tagged_already)?
			}
			Node::SequenceStart { .. } | Node::MappingStart { .. } => true,
			Node::Void => false,
			Node::SequenceEnd | Node::MappingEnd => {
				return Err(Error::value(END_OF_STREAM, None));
			}
		};
		if some {
			visitor.visit_some(self)
		} else {
			self.take()?;
			visitor.visit_none()
		}
	}

	fn deserialize_unit<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
		let tagged_already = self.in_enum.is_some();
		let (node, mark) = self.take()?;
		let path = self.path;
		marked(
			match node {
				Node::Alias(id) => self.jump(*id, |de| de.deserialize_unit(visitor)),
				Node::Scalar { tag, value, style } => {
					if null_scalar(tag.as_deref(), value, *style, tagged_already) {
						visitor.visit_unit()
					} else {
						Err(Error::invalid_value(Unexpected::Str(value), &"null"))
					}
				}
				Node::Void => visitor.visit_unit(),
				other => Err(invalid_type::<P>(other, &visitor)),
			},
			mark,
			&path,
		)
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
		let (_, mark) = self.events.peek()?;
		self.events.enter(mark)?;
		let result = visitor.visit_newtype_struct(&mut *self);
		self.events.leave();
		result
	}

	fn deserialize_seq<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
		let (node, mark) = self.take()?;
		let path = self.path;
		marked(
			match node {
				Node::Alias(id) => self.jump(*id, |de| de.deserialize_seq(visitor)),
				Node::SequenceStart { .. } => self.sequence(visitor, mark),
				other if absent(other) => visitor.visit_seq(Items {
					de: self,
					len: 0,
					empty: true,
				}),
				other => Err(invalid_type::<P>(other, &visitor)),
			},
			mark,
			&path,
		)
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
		let (node, mark) = self.take()?;
		let path = self.path;
		marked(
			match node {
				Node::Alias(id) => self.jump(*id, |de| de.deserialize_map(visitor)),
				Node::MappingStart { .. } => self.mapping(visitor, mark),
				other if absent(other) => visitor.visit_map(Entries {
					de: self,
					len: 0,
					empty: true,
					key: None,
				}),
				other => Err(invalid_type::<P>(other, &visitor)),
			},
			mark,
			&path,
		)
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
		name: &'static str,
		variants: &'static [&'static str],
		visitor: V,
	) -> Result<V::Value, Error> {
		let (node, mark) = self.events.peek()?;
		let path = self.path;
		if let Some(current) = &self.in_enum {
			if matches!(node, Node::Scalar { value, .. } if !value.is_empty()) {
				return marked(visitor.visit_enum(Unit { de: self }), mark, &path);
			}
			let message = match current.name {
				Some(outer) => format!(
					"deserializing nested enum in {outer}::{} from YAML is not supported yet",
					current.tag
				),
				None => format!(
					"deserializing nested enum in !{} from YAML is not supported yet",
					current.tag
				),
			};
			return marked(Err(Error::message(message)), mark, &path);
		}
		let result = match node {
			Node::Alias(id) => {
				self.take()?;
				self.jump(*id, |de| de.deserialize_enum(name, variants, visitor))
			}
			Node::Scalar { tag, .. } | Node::SequenceStart { tag } | Node::MappingStart { tag } => {
				if let Some(tag) = tag.as_deref().and_then(Tag::local_name) {
					return visitor.visit_enum(Variant {
						de: self,
						name: Some(name),
						tag,
					});
				}
				match node {
					Node::SequenceStart { .. } => {
						Err(Error::invalid_type(Unexpected::Seq, &TAGGED))
					}
					Node::MappingStart { .. } => Err(Error::invalid_type(Unexpected::Map, &TAGGED)),
					_ => visitor.visit_enum(Unit { de: self }),
				}
			}
			Node::Void | Node::SequenceEnd | Node::MappingEnd => {
				Err(Error::value(END_OF_STREAM, None))
			}
		};
		marked(result, mark, &path)
	}

	fn deserialize_identifier<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
		self.deserialize_str(visitor)
	}
}

/// The variant of an enum read from a node with no tag left to read: the
/// node itself is the variant's name, and it carries no data.
struct Unit<'b, 'a, 'd, P: Policy> {
	de: &'b mut NodeDe<'a, 'd, P>,
}

impl<'de, 'b, 'a, 'd, P: Policy> EnumAccess<'de> for Unit<'b, 'a, 'd, P> {
	type Error = Error;
	type Variant = Self;

	fn variant_seed<V: DeserializeSeed<'de>>(self, seed: V) -> Result<(V::Value, Self), Error> {
		let value = seed.deserialize(&mut *self.de)?;
		Ok((value, self))
	}
}

impl<'de, 'b, 'a, 'd, P: Policy> VariantAccess<'de> for Unit<'b, 'a, 'd, P> {
	type Error = Error;

	fn unit_variant(self) -> Result<(), Error> {
		Ok(())
	}

	fn newtype_variant_seed<T: DeserializeSeed<'de>>(self, _seed: T) -> Result<T::Value, Error> {
		Err(Error::invalid_type(
			Unexpected::UnitVariant,
			&"newtype variant",
		))
	}

	fn tuple_variant<V: Visitor<'de>>(self, _len: usize, _visitor: V) -> Result<V::Value, Error> {
		Err(Error::invalid_type(
			Unexpected::UnitVariant,
			&"tuple variant",
		))
	}

	fn struct_variant<V: Visitor<'de>>(
		self,
		_fields: &'static [&'static str],
		_visitor: V,
	) -> Result<V::Value, Error> {
		Err(Error::invalid_type(
			Unexpected::UnitVariant,
			&"struct variant",
		))
	}
}

/// The text of a scalar that a typed request may read: a plain scalar, or a
/// literal block that carries exactly the tag the request asks for, unless an
/// enum has already read that tag.
fn readable<'n>(node: &'n Node, expected: &[u8], tagged_already: bool) -> Option<&'n str> {
	match node {
		Node::Scalar {
			style: ScalarStyle::Plain,
			value,
			..
		} => Some(value),
		Node::Scalar {
			tag: Some(tag),
			style: ScalarStyle::Literal,
			value,
		} if tag.is(expected) && !tagged_already => Some(value),
		_ => None,
	}
}

/// The error of a node that a typed request does not accept, as the error
/// `yaml_serde` gives for it.
fn invalid_type<P: Policy>(node: &Node, expected: &dyn Expected) -> Error {
	match node {
		Node::Scalar { tag, value, style } => {
			match NodeDe::<P>::scalar(Reject(expected), value, *style, tag.as_deref(), false) {
				Ok(never) => match never {},
				Err(error) => error,
			}
		}
		Node::SequenceStart { .. } => Error::invalid_type(Unexpected::Seq, expected),
		Node::MappingStart { .. } => Error::invalid_type(Unexpected::Map, expected),
		Node::Alias(_) | Node::Void | Node::SequenceEnd | Node::MappingEnd => {
			Error::value(END_OF_STREAM, None)
		}
	}
}

/// A visitor that accepts no value. It only names what was expected, so the
/// error of a scalar that does not fit is the error a plain visitor gives.
struct Reject<'a>(&'a dyn Expected);

/// The value type of [`Reject`]: no value is ever built.
enum Never {}

impl<'de> Visitor<'de> for Reject<'_> {
	type Value = Never;

	fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		Expected::fmt(self.0, formatter)
	}
}

/// The error of a node, with the position of the node and the path to it.
fn marked<T>(result: Result<T, Error>, mark: Mark, path: &Path<'_>) -> Result<T, Error> {
	result.map_err(|error| error.at(mark, || path.to_string()))
}

/// A node that reads as an empty sequence or mapping: no node at all, or a
/// plain scalar with no text.
fn absent(node: &Node) -> bool {
	match node {
		Node::Void => true,
		Node::Scalar {
			value,
			style: ScalarStyle::Plain,
			..
		} => value.is_empty(),
		_ => false,
	}
}

/// Whether a scalar reads as null for a unit request.
fn null_scalar(tag: Option<&Tag>, value: &str, style: ScalarStyle, tagged_already: bool) -> bool {
	if !matches!(style, ScalarStyle::Plain) {
		return false;
	}
	match tag {
		Some(tag) if !tagged_already => tag.is(NULL) && null(value),
		_ => value.is_empty() || null(value),
	}
}

/// Whether a scalar is a value for an option request. A `!!null` scalar that
/// does not spell null is refused.
fn some_scalar(
	tag: Option<&Tag>,
	value: &str,
	style: ScalarStyle,
	tagged_already: bool,
) -> Result<bool, Error> {
	if !matches!(style, ScalarStyle::Plain) {
		return Ok(true);
	}
	match tag {
		Some(tag) if !tagged_already => {
			if !tag.is(NULL) {
				Ok(true)
			} else if null(value) {
				Ok(false)
			} else {
				Err(Error::invalid_value(Unexpected::Str(value), &"null"))
			}
		}
		_ => Ok(!value.is_empty() && !null(value)),
	}
}

#[cfg(test)]
#[path = "request_tests.rs"]
mod tests;
