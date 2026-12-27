//! Serializing straight to YAML text, without building a value.
//!
//! Adapted from `yaml_serde` (`src/ser.rs`); see `yaml/LICENSE-libyaml`.

use std::fmt::{self, Display};

use serde::ser::{self, Serialize};

use crate::emit::analyze::Style;
use crate::emit::style::{float32_text, requested_style};
use crate::emit::{Emitter, Event};
use crate::error::Error;
use crate::number::float_text;
use crate::ser::{DISPLAY_FAILED, EMPTY_TAG};

const BYTES_UNSUPPORTED: &str =
	"serialization and deserialization of bytes in YAML is not implemented";
const NESTED_ENUM: &str = "serializing nested enums in YAML is not supported yet";

/// The YAML text of `value`.
pub fn to_string<T: ?Sized + Serialize>(value: &T) -> Result<String, Error> {
	let mut serializer = Serializer {
		depth: 0,
		state: State::Nothing,
		emitter: Emitter::new(),
	};
	value.serialize(&mut serializer)?;
	Ok(serializer.emitter.finish())
}

/// What the serializer expects of the next string. A map of one entry may be a
/// tagged value: its key then names the tag, and the value follows it.
enum State {
	Nothing,
	CheckForTag,
	CheckForDuplicateTag,
	FoundTag(String),
	AlreadyTagged,
}

/// Lays out the events of one value. `depth` counts the nodes that are open,
/// so that the document starts with the outermost one and ends with it.
struct Serializer {
	depth: usize,
	state: State,
	emitter: Emitter,
}

impl Serializer {
	fn emit_scalar(&mut self, value: String, style: Style) -> Result<(), Error> {
		self.flush_mapping_start()?;
		let tag = self.take_tag();
		self.value_start()?;
		self.emitter.emit(Event::Scalar { tag, value, style })?;
		self.value_end()
	}

	fn emit_sequence_start(&mut self) -> Result<(), Error> {
		self.flush_mapping_start()?;
		self.value_start()?;
		let tag = self.take_tag();
		self.emitter.emit(Event::SequenceStart { tag })
	}

	fn emit_sequence_end(&mut self) -> Result<(), Error> {
		self.emitter.emit(Event::SequenceEnd)?;
		self.value_end()
	}

	fn emit_mapping_start(&mut self) -> Result<(), Error> {
		self.flush_mapping_start()?;
		self.value_start()?;
		let tag = self.take_tag();
		self.emitter.emit(Event::MappingStart { tag })
	}

	fn emit_mapping_end(&mut self) -> Result<(), Error> {
		self.emitter.emit(Event::MappingEnd)?;
		self.value_end()
	}

	fn value_start(&mut self) -> Result<(), Error> {
		if self.depth == 0 {
			self.emitter.emit(Event::DocumentStart)?;
		}
		self.depth = self.depth.saturating_add(1);
		Ok(())
	}

	fn value_end(&mut self) -> Result<(), Error> {
		self.depth = self.depth.saturating_sub(1);
		if self.depth == 0 {
			self.emitter.emit(Event::DocumentEnd)?;
		}
		Ok(())
	}

	/// The tag the next node carries, if a variant or a tagged key set one. The
	/// tag is written with its `!`, and cut before a NUL, as the library passed
	/// it on as a C string.
	fn take_tag(&mut self) -> Option<String> {
		match std::mem::replace(&mut self.state, State::Nothing) {
			State::FoundTag(tag) => {
				let tagged = if tag.starts_with('!') {
					tag
				} else {
					format!("!{tag}")
				};
				Some(tagged.split('\0').next().unwrap_or_default().to_owned())
			}
			state => {
				self.state = state;
				None
			}
		}
	}

	/// A map of one entry that did not show a tag is a plain mapping: its
	/// start is written before the key.
	fn flush_mapping_start(&mut self) -> Result<(), Error> {
		match self.state {
			State::CheckForTag => {
				self.state = State::Nothing;
				self.emit_mapping_start()
			}
			State::CheckForDuplicateTag => {
				self.state = State::Nothing;
				Ok(())
			}
			_ => Ok(()),
		}
	}

	/// Records the variant name that the next node carries as its tag. A
	/// variant cannot hold a variant, as its tag would have no place.
	fn enter_variant(&mut self, variant: &'static str) -> Result<(), Error> {
		if variant.is_empty() {
			return Err(Error::value(EMPTY_TAG, None));
		}
		if matches!(self.state, State::FoundTag(_)) {
			return Err(Error::value(NESTED_ENUM, None));
		}
		self.state = State::FoundTag(variant.to_owned());
		Ok(())
	}
}

macro_rules! integers {
	($($method:ident: $ty:ty),* $(,)?) => {
		$(
			fn $method(self, value: $ty) -> Result<(), Error> {
				self.emit_scalar(value.to_string(), Style::Plain)
			}
		)*
	};
}

impl ser::Serializer for &mut Serializer {
	type Ok = ();
	type Error = Error;

	type SerializeSeq = Self;
	type SerializeTuple = Self;
	type SerializeTupleStruct = Self;
	type SerializeTupleVariant = Self;
	type SerializeMap = Self;
	type SerializeStruct = Self;
	type SerializeStructVariant = Self;

	fn serialize_bool(self, value: bool) -> Result<(), Error> {
		let text = if value { "true" } else { "false" };
		self.emit_scalar(text.to_owned(), Style::Plain)
	}

	integers! {
		serialize_i8: i8,
		serialize_i16: i16,
		serialize_i32: i32,
		serialize_i64: i64,
		serialize_i128: i128,
		serialize_u8: u8,
		serialize_u16: u16,
		serialize_u32: u32,
		serialize_u64: u64,
		serialize_u128: u128,
	}

	fn serialize_f32(self, value: f32) -> Result<(), Error> {
		self.emit_scalar(float32_text(value), Style::Plain)
	}

	fn serialize_f64(self, value: f64) -> Result<(), Error> {
		self.emit_scalar(float_text(value), Style::Plain)
	}

	fn serialize_char(self, value: char) -> Result<(), Error> {
		self.emit_scalar(value.to_string(), Style::SingleQuoted)
	}

	fn serialize_str(self, value: &str) -> Result<(), Error> {
		self.emit_scalar(value.to_owned(), requested_style(value))
	}

	fn serialize_bytes(self, _value: &[u8]) -> Result<(), Error> {
		Err(Error::value(BYTES_UNSUPPORTED, None))
	}

	fn serialize_unit(self) -> Result<(), Error> {
		self.emit_scalar("null".to_owned(), Style::Plain)
	}

	fn serialize_unit_struct(self, _name: &'static str) -> Result<(), Error> {
		self.serialize_unit()
	}

	fn serialize_unit_variant(
		self,
		_name: &'static str,
		_index: u32,
		variant: &'static str,
	) -> Result<(), Error> {
		self.serialize_str(variant)
	}

	fn serialize_newtype_struct<T: ?Sized + Serialize>(
		self,
		_name: &'static str,
		value: &T,
	) -> Result<(), Error> {
		value.serialize(self)
	}

	fn serialize_newtype_variant<T: ?Sized + Serialize>(
		self,
		_name: &'static str,
		_index: u32,
		variant: &'static str,
		value: &T,
	) -> Result<(), Error> {
		self.enter_variant(variant)?;
		value.serialize(self)
	}

	fn serialize_none(self) -> Result<(), Error> {
		self.serialize_unit()
	}

	fn serialize_some<T: ?Sized + Serialize>(self, value: &T) -> Result<(), Error> {
		value.serialize(self)
	}

	fn serialize_seq(self, _len: Option<usize>) -> Result<Self::SerializeSeq, Error> {
		self.emit_sequence_start()?;
		Ok(self)
	}

	fn serialize_tuple(self, _len: usize) -> Result<Self::SerializeTuple, Error> {
		self.emit_sequence_start()?;
		Ok(self)
	}

	fn serialize_tuple_struct(
		self,
		_name: &'static str,
		_len: usize,
	) -> Result<Self::SerializeTupleStruct, Error> {
		self.emit_sequence_start()?;
		Ok(self)
	}

	fn serialize_tuple_variant(
		self,
		_name: &'static str,
		_index: u32,
		variant: &'static str,
		_len: usize,
	) -> Result<Self::SerializeTupleVariant, Error> {
		self.enter_variant(variant)?;
		self.emit_sequence_start()?;
		Ok(self)
	}

	fn serialize_map(self, len: Option<usize>) -> Result<Self::SerializeMap, Error> {
		if len == Some(1) {
			self.state = if matches!(self.state, State::FoundTag(_)) {
				self.emit_mapping_start()?;
				State::CheckForDuplicateTag
			} else {
				State::CheckForTag
			};
		} else {
			self.emit_mapping_start()?;
		}
		Ok(self)
	}

	fn serialize_struct(
		self,
		_name: &'static str,
		_len: usize,
	) -> Result<Self::SerializeStruct, Error> {
		self.emit_mapping_start()?;
		Ok(self)
	}

	fn serialize_struct_variant(
		self,
		_name: &'static str,
		_index: u32,
		variant: &'static str,
		_len: usize,
	) -> Result<Self::SerializeStructVariant, Error> {
		self.enter_variant(variant)?;
		self.emit_mapping_start()?;
		Ok(self)
	}

	fn collect_str<T: ?Sized + Display>(self, value: &T) -> Result<(), Error> {
		let pieces = display_pieces(value)?;
		let in_tag_position =
			matches!(self.state, State::CheckForTag | State::CheckForDuplicateTag);
		if !in_tag_position {
			return self.serialize_str(&pieces.text);
		}
		match pieces.shape {
			Shape::Tag => {
				if matches!(self.state, State::CheckForDuplicateTag) {
					Err(Error::value(NESTED_ENUM, None))
				} else {
					self.state = State::FoundTag(pieces.tag_name());
					Ok(())
				}
			}
			_ => self.serialize_str(pieces.tag_position_text()),
		}
	}
}

/// What a `Display` writes, kept whole, with the shape that decides whether it
/// names a tag: a `!` on its own, then one piece. Only the first piece can be
/// the bang.
struct Pieces {
	text: String,
	shape: Shape,
}

enum Shape {
	Empty,
	Bang,
	/// The bang and one piece: `text` is the tag, with its `!`.
	Tag,
	/// Anything else. `bang_dropped` is set when the text began with a bang and
	/// went on past it; a tag position reads that text without the bang.
	NotTag {
		bang_dropped: bool,
	},
}

impl fmt::Write for Pieces {
	fn write_str(&mut self, piece: &str) -> fmt::Result {
		if piece.is_empty() {
			return Ok(());
		}
		let current = std::mem::replace(&mut self.shape, Shape::Empty);
		self.shape = match current {
			Shape::Empty if piece == "!" => Shape::Bang,
			Shape::Empty => Shape::NotTag {
				bang_dropped: false,
			},
			Shape::Bang => Shape::Tag,
			Shape::Tag => Shape::NotTag { bang_dropped: true },
			Shape::NotTag { bang_dropped } => Shape::NotTag { bang_dropped },
		};
		self.text.push_str(piece);
		Ok(())
	}
}

impl Pieces {
	/// The name of the tag, without its bang. Only for the shape `Tag`.
	fn tag_name(&self) -> String {
		self.text.strip_prefix('!').unwrap_or_default().to_owned()
	}

	/// The text as a tag position reads it: without the bang when the bang was
	/// taken as the start of a tag.
	fn tag_position_text(&self) -> &str {
		match self.shape {
			Shape::NotTag { bang_dropped: true } => {
				self.text.strip_prefix('!').unwrap_or(&self.text)
			}
			_ => &self.text,
		}
	}
}

/// Collects what `value` writes with its `Display`. A `Display` that fails is
/// an error here, not a panic.
fn display_pieces<T: ?Sized + Display>(value: &T) -> Result<Pieces, Error> {
	let mut pieces = Pieces {
		text: String::new(),
		shape: Shape::Empty,
	};
	fmt::write(&mut pieces, format_args!("{value}"))
		.map_err(|_| <Error as ser::Error>::custom(DISPLAY_FAILED))?;
	Ok(pieces)
}

/// Sequence elements. The four traits share one body: each element is
/// serialized in place, and the end writes the sequence end.
macro_rules! elements {
	($($trait:ident :: $method:ident),* $(,)?) => {
		$(
			impl ser::$trait for &mut Serializer {
				type Ok = ();
				type Error = Error;

				fn $method<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), Error> {
					value.serialize(&mut **self)
				}

				fn end(self) -> Result<(), Error> {
					self.emit_sequence_end()
				}
			}
		)*
	};
}

elements! {
	SerializeSeq::serialize_element,
	SerializeTuple::serialize_element,
	SerializeTupleStruct::serialize_field,
	SerializeTupleVariant::serialize_field,
}

impl ser::SerializeMap for &mut Serializer {
	type Ok = ();
	type Error = Error;

	fn serialize_key<T: ?Sized + Serialize>(&mut self, key: &T) -> Result<(), Error> {
		self.flush_mapping_start()?;
		key.serialize(&mut **self)
	}

	fn serialize_value<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), Error> {
		value.serialize(&mut **self)
	}

	fn serialize_entry<K: ?Sized + Serialize, V: ?Sized + Serialize>(
		&mut self,
		key: &K,
		value: &V,
	) -> Result<(), Error> {
		key.serialize(&mut **self)?;
		let tagged = matches!(self.state, State::FoundTag(_));
		value.serialize(&mut **self)?;
		if tagged {
			self.state = State::AlreadyTagged;
		}
		Ok(())
	}

	fn end(self) -> Result<(), Error> {
		if matches!(self.state, State::CheckForTag) {
			self.emit_mapping_start()?;
		}
		if !matches!(self.state, State::AlreadyTagged) {
			self.emit_mapping_end()?;
		}
		self.state = State::Nothing;
		Ok(())
	}
}

impl ser::SerializeStruct for &mut Serializer {
	type Ok = ();
	type Error = Error;

	fn serialize_field<T: ?Sized + Serialize>(
		&mut self,
		key: &'static str,
		value: &T,
	) -> Result<(), Error> {
		ser::Serializer::serialize_str(&mut **self, key)?;
		value.serialize(&mut **self)
	}

	fn end(self) -> Result<(), Error> {
		self.emit_mapping_end()
	}
}

impl ser::SerializeStructVariant for &mut Serializer {
	type Ok = ();
	type Error = Error;

	fn serialize_field<T: ?Sized + Serialize>(
		&mut self,
		key: &'static str,
		value: &T,
	) -> Result<(), Error> {
		ser::Serializer::serialize_str(&mut **self, key)?;
		value.serialize(&mut **self)
	}

	fn end(self) -> Result<(), Error> {
		self.emit_mapping_end()
	}
}
