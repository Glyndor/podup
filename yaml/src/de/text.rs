//! Reading from text. Follows `yaml_serde`'s `de.rs` and `loader.rs`; see
//! `yaml/LICENSE-libyaml`.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects, clippy::expect_used))]

use serde::de::Visitor;

use super::events::Events;
use super::node::NodeDe;
use super::single;
use crate::document::{Document, Loader};
use crate::error::{Error, END_OF_STREAM, MORE_THAN_ONE_DOCUMENT};
use crate::limits::Limits;
use crate::policy::Shipped;

const INCOMPLETE_UTF8: &str = "incomplete UTF-8 octet sequence";

/// A deserializer over YAML text. Used as a deserializer, it reads one
/// document; iterated, it yields one deserializer for each document.
pub struct Deserializer<'de> {
	state: State<'de>,
}

/// Where a deserializer is in its reading.
enum State<'de> {
	/// The text, not yet split into documents.
	Text(&'de str),
	/// The documents that are left, from the next one on.
	Documents(Box<Loader<'de>>),
	/// One document, to be read as the value of the deserializer.
	Document(Document),
	/// Bytes that are not UTF-8: the error of the first bad octet.
	Failed(Error),
	/// Nothing is left to read.
	Done,
}

/// The value of the only document of `input`.
pub fn from_str<'de, T: serde::Deserialize<'de>>(input: &'de str) -> Result<T, Error> {
	T::deserialize(Deserializer::from_str(input))
}

/// The value of the only document of `input`, which must be UTF-8.
pub fn from_slice<'de, T: serde::Deserialize<'de>>(input: &'de [u8]) -> Result<T, Error> {
	T::deserialize(Deserializer::from_slice(input))
}

impl<'de> Deserializer<'de> {
	/// A deserializer over `input`.
	#[allow(clippy::should_implement_trait)]
	pub fn from_str(input: &'de str) -> Self {
		Deserializer {
			state: State::Text(input),
		}
	}

	/// A deserializer over `input`. Bytes that are not UTF-8 are refused with
	/// the error the reader gives for the first bad octet.
	pub fn from_slice(input: &'de [u8]) -> Self {
		let state = match std::str::from_utf8(input) {
			Ok(text) => State::Text(text),
			Err(error) => State::Failed(utf8_error(input, error.valid_up_to())),
		};
		Deserializer { state }
	}

	/// Read the value of this deserializer with `visit`. Text is read as one
	/// document with the same checks as `from_str`; a document that holds an
	/// error reports it once the value has been visited.
	fn run<T>(
		self,
		visit: impl FnOnce(&mut NodeDe<'_, '_, Shipped>) -> Result<T, Error>,
	) -> Result<T, Error> {
		match self.state {
			State::Text(text) => single::<Shipped, T>(text, Limits::default(), true, |events| {
				visit(&mut NodeDe::new(events))
			}),
			State::Documents(_) => Err(Error::value(MORE_THAN_ONE_DOCUMENT, None)),
			State::Document(document) => {
				let mut events = Events::new(&document, &Limits::default());
				let value = visit(&mut NodeDe::new(&mut events))?;
				match document.error() {
					Some(error) => Err(error.clone()),
					None => Ok(value),
				}
			}
			State::Failed(error) => Err(error),
			State::Done => Err(Error::value(END_OF_STREAM, None)),
		}
	}
}

/// Each request without arguments reads the value with the same request of
/// the node cursor.
macro_rules! forward {
	($($method:ident)*) => {
		$(
			fn $method<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
				self.run(|node| node.$method(visitor))
			}
		)*
	};
}

impl<'de> serde::Deserializer<'de> for Deserializer<'de> {
	type Error = Error;

	forward! {
		deserialize_any deserialize_bool
		deserialize_i8 deserialize_i16 deserialize_i32 deserialize_i64 deserialize_i128
		deserialize_u8 deserialize_u16 deserialize_u32 deserialize_u64 deserialize_u128
		deserialize_f32 deserialize_f64 deserialize_char deserialize_str deserialize_string
		deserialize_bytes deserialize_byte_buf deserialize_option deserialize_unit
		deserialize_seq deserialize_map deserialize_identifier deserialize_ignored_any
	}

	fn deserialize_unit_struct<V: Visitor<'de>>(
		self,
		name: &'static str,
		visitor: V,
	) -> Result<V::Value, Error> {
		self.run(|node| node.deserialize_unit_struct(name, visitor))
	}

	fn deserialize_newtype_struct<V: Visitor<'de>>(
		self,
		name: &'static str,
		visitor: V,
	) -> Result<V::Value, Error> {
		self.run(|node| node.deserialize_newtype_struct(name, visitor))
	}

	fn deserialize_tuple<V: Visitor<'de>>(self, len: usize, visitor: V) -> Result<V::Value, Error> {
		self.run(|node| node.deserialize_tuple(len, visitor))
	}

	fn deserialize_tuple_struct<V: Visitor<'de>>(
		self,
		name: &'static str,
		len: usize,
		visitor: V,
	) -> Result<V::Value, Error> {
		self.run(|node| node.deserialize_tuple_struct(name, len, visitor))
	}

	fn deserialize_struct<V: Visitor<'de>>(
		self,
		name: &'static str,
		fields: &'static [&'static str],
		visitor: V,
	) -> Result<V::Value, Error> {
		self.run(|node| node.deserialize_struct(name, fields, visitor))
	}

	fn deserialize_enum<V: Visitor<'de>>(
		self,
		name: &'static str,
		variants: &'static [&'static str],
		visitor: V,
	) -> Result<V::Value, Error> {
		self.run(|node| node.deserialize_enum(name, variants, visitor))
	}
}

impl<'de> Iterator for Deserializer<'de> {
	type Item = Self;

	fn next(&mut self) -> Option<Self> {
		match std::mem::replace(&mut self.state, State::Done) {
			State::Text(text) => {
				self.state = State::Documents(Box::new(Loader::new(text, Limits::default())));
				self.next()
			}
			State::Documents(mut loader) => {
				let item = loader.next_document().map(|document| Deserializer {
					state: State::Document(document),
				});
				self.state = State::Documents(loader);
				item
			}
			// The failure is yielded once, and the iteration then ends.
			State::Failed(error) => Some(Deserializer {
				state: State::Failed(error),
			}),
			state => {
				self.state = state;
				None
			}
		}
	}
}

/// The error the reader gives for the octet at `at` of `input`, which is not
/// UTF-8. Follows the decoding of the UTF-8 arm of `yaml_parser_update_buffer`
/// in libyaml, so the problem and the offset are the same. The checks run in
/// the same order, and every octet is read through `get`.
fn utf8_error(input: &[u8], at: usize) -> Error {
	let Some(&first) = input.get(at) else {
		return Error::character(INCOMPLETE_UTF8, at);
	};
	let (width, payload) = if first & 0x80 == 0 {
		(1, 0x7F)
	} else if first & 0xE0 == 0xC0 {
		(2, 0x1F)
	} else if first & 0xF0 == 0xE0 {
		(3, 0x0F)
	} else if first & 0xF8 == 0xF0 {
		(4, 0x07)
	} else {
		return Error::character("invalid leading UTF-8 octet", at);
	};
	if input.len().saturating_sub(at) < width {
		return Error::character(INCOMPLETE_UTF8, at);
	}
	let mut value = u32::from(first & payload);
	for k in 1..width {
		let place = at.saturating_add(k);
		let Some(&octet) = input.get(place) else {
			return Error::character(INCOMPLETE_UTF8, at);
		};
		if octet & 0xC0 != 0x80 {
			return Error::character("invalid trailing UTF-8 octet", place);
		}
		value = value.wrapping_shl(6) | u32::from(octet & 0x3F);
	}
	let long_enough = match width {
		2 => value >= 0x80,
		3 => value >= 0x800,
		4 => value >= 0x10000,
		_ => true,
	};
	if !long_enough {
		return Error::character("invalid length of a UTF-8 sequence", at);
	}
	// Reached only when the sequence has the right length, so the value is a
	// surrogate or past U+10FFFF: those are the only refusals left.
	Error::character("invalid Unicode character", at)
}

#[cfg(test)]
#[path = "text_tests.rs"]
mod tests;
