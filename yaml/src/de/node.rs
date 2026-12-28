//! The nodes of one document as a serde deserializer. Follows `yaml_serde`'s
//! `de.rs`; see `yaml/LICENSE-libyaml`.

use std::marker::PhantomData;

use serde::de::value::StrDeserializer;
use serde::de::{
	Deserialize, DeserializeSeed, EnumAccess, IgnoredAny, MapAccess, SeqAccess, VariantAccess,
	Visitor,
};
use serde::Deserializer;

use super::events::Events;
use super::path::Path;
use super::tree::typed;
use crate::document::Node;
use crate::error::{Error, Mark, END_OF_STREAM};
use crate::parser::Tag;
use crate::policy::Policy;
use crate::resolve::{Integer, Resolved};
use crate::scanner::ScalarStyle;

/// A cursor over the nodes of one document, read through serde.
pub(super) struct NodeDe<'a, 'd, P: Policy> {
	pub(super) events: &'a mut Events<'d>,
	pub(super) path: Path<'a>,
	pub(super) in_enum: Option<InEnum>,
	policy: PhantomData<P>,
}

/// The tag a node was read under, when an enum is read from it.
pub(super) struct InEnum {
	pub(super) name: Option<&'static str>,
	pub(super) tag: String,
}

/// The items of a sequence, counted from `len` on.
pub(super) struct Items<'b, 'a, 'd, P: Policy> {
	pub(super) de: &'b mut NodeDe<'a, 'd, P>,
	pub(super) len: usize,
	pub(super) empty: bool,
}

/// The entries of a mapping, counted from `len` on, and the key of the entry
/// being read.
pub(super) struct Entries<'b, 'a, 'd, P: Policy> {
	pub(super) de: &'b mut NodeDe<'a, 'd, P>,
	pub(super) len: usize,
	pub(super) empty: bool,
	pub(super) key: Option<&'d str>,
}

/// The variant of a tagged node: its tag, read as the variant's name.
pub(super) struct Variant<'b, 'a, 'd, P: Policy> {
	pub(super) de: &'b mut NodeDe<'a, 'd, P>,
	pub(super) name: Option<&'static str>,
	pub(super) tag: String,
}

impl<'a, 'd, P: Policy> NodeDe<'a, 'd, P> {
	/// A cursor at the root of the document.
	pub(super) fn new(events: &'a mut Events<'d>) -> Self {
		NodeDe {
			events,
			path: Path::Root,
			in_enum: None,
			policy: PhantomData,
		}
	}

	/// A cursor at `path`, over the same nodes as `events`.
	pub(super) fn at<'b>(events: &'b mut Events<'d>, path: Path<'b>) -> NodeDe<'b, 'd, P> {
		NodeDe {
			events,
			path,
			in_enum: None,
			policy: PhantomData,
		}
	}

	/// Take the next node. The tag an enum was read under applies to that node
	/// only.
	pub(super) fn take(&mut self) -> Result<(&'d Node, Mark), Error> {
		let event = self.events.read()?;
		self.in_enum = None;
		Ok(event)
	}

	/// Visit the node that anchor `id` names, with the path of an alias.
	pub(super) fn jump<T>(
		&mut self,
		id: usize,
		visit: impl FnOnce(&mut NodeDe<'_, 'd, P>) -> Result<T, Error>,
	) -> Result<T, Error> {
		let parent = self.path;
		self.events.replay(id, |events| {
			visit(&mut NodeDe::at(events, Path::Alias { parent: &parent }))
		})
	}

	/// A scalar, typed by its text and its tag. A tag that an enum has already
	/// read is not read again.
	pub(super) fn scalar<'de, V: Visitor<'de>>(
		visitor: V,
		value: &str,
		style: ScalarStyle,
		tag: Option<&Tag>,
		tagged_already: bool,
	) -> Result<V::Value, Error> {
		match typed::<P>(value, style, if tagged_already { None } else { tag })? {
			Resolved::Null => visitor.visit_unit(),
			Resolved::Bool(value) => visitor.visit_bool(value),
			Resolved::Integer(Integer::Unsigned(value)) => visitor.visit_u64(value),
			Resolved::Integer(Integer::Signed(value)) => visitor.visit_i64(value),
			Resolved::Integer(Integer::Unsigned128(value)) => visitor.visit_u128(value),
			Resolved::Integer(Integer::Signed128(value)) => visitor.visit_i128(value),
			Resolved::Float(value) => visitor.visit_f64(value),
			Resolved::String(text) => visitor.visit_str(text),
		}
	}

	/// Any value of the document, to any visitor.
	pub(super) fn any<'de, V: Visitor<'de>>(&mut self, visitor: V) -> Result<V::Value, Error> {
		let tagged_already = self.in_enum.is_some();
		let (node, mark) = self.events.peek()?;
		let tag = match node {
			Node::Scalar { tag, .. } | Node::SequenceStart { tag } | Node::MappingStart { tag } => {
				tag.as_deref()
			}
			_ => None,
		};
		let result = match enum_tag(tag, tagged_already) {
			Some(tag) => visitor.visit_enum(Variant {
				de: &mut *self,
				name: None,
				tag,
			}),
			None => {
				let (node, mark) = self.take()?;
				match node {
					Node::Alias(id) => self.jump(*id, |de| de.any(visitor)),
					Node::Scalar { tag, value, style } => {
						Self::scalar(visitor, value, *style, tag.as_deref(), tagged_already)
					}
					Node::SequenceStart { .. } => self.sequence(visitor, mark),
					Node::MappingStart { .. } => self.mapping(visitor, mark),
					Node::Void => visitor.visit_none(),
					Node::SequenceEnd | Node::MappingEnd => Err(Error::value(END_OF_STREAM, None)),
				}
			}
		};
		result.map_err(|error| error.at(mark, || self.path.to_string()))
	}

	/// A sequence, read by `visitor`; the items it leaves unread are read and
	/// skipped, and their count must match the sequence.
	pub(super) fn sequence<'de, V: Visitor<'de>>(
		&mut self,
		visitor: V,
		mark: Mark,
	) -> Result<V::Value, Error> {
		self.events.enter(mark)?;
		let mut items = Items {
			de: &mut *self,
			len: 0,
			empty: false,
		};
		let value = visitor.visit_seq(&mut items);
		let len = items.len;
		self.events.leave();
		let value = value?;
		self.end_sequence(len)?;
		Ok(value)
	}

	/// Skip the items after the first `len`, and refuse a count that is not
	/// the length the visitor was given.
	fn end_sequence(&mut self, len: usize) -> Result<(), Error> {
		let mut items = Items {
			de: &mut *self,
			len,
			empty: false,
		};
		while items.next_element::<IgnoredAny>()?.is_some() {}
		let total = items.len;
		let (node, _) = self.take()?;
		if !matches!(node, Node::SequenceEnd | Node::Void) {
			return Err(Error::value(END_OF_STREAM, None));
		}
		if total == len {
			return Ok(());
		}
		let expected = if len == 1 {
			"sequence of 1 element".to_owned()
		} else {
			format!("sequence of {len} elements")
		};
		Err(<Error as serde::de::Error>::invalid_length(
			total,
			&expected.as_str(),
		))
	}

	/// A mapping, read by `visitor`; the entries it leaves unread are read and
	/// skipped, and their count must match the mapping.
	pub(super) fn mapping<'de, V: Visitor<'de>>(
		&mut self,
		visitor: V,
		mark: Mark,
	) -> Result<V::Value, Error> {
		self.events.enter(mark)?;
		let mut entries = Entries {
			de: &mut *self,
			len: 0,
			empty: false,
			key: None,
		};
		let value = visitor.visit_map(&mut entries);
		let len = entries.len;
		self.events.leave();
		let value = value?;
		self.end_mapping(len)?;
		Ok(value)
	}

	/// Skip the entries after the first `len`, and refuse a count that is not
	/// the length the visitor was given.
	fn end_mapping(&mut self, len: usize) -> Result<(), Error> {
		let mut entries = Entries {
			de: &mut *self,
			len,
			empty: false,
			key: None,
		};
		while entries.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
		let total = entries.len;
		let (node, _) = self.take()?;
		if !matches!(node, Node::MappingEnd | Node::Void) {
			return Err(Error::value(END_OF_STREAM, None));
		}
		if total == len {
			return Ok(());
		}
		let expected = if len == 1 {
			"map containing 1 entry".to_owned()
		} else {
			format!("map containing {len} entries")
		};
		Err(<Error as serde::de::Error>::invalid_length(
			total,
			&expected.as_str(),
		))
	}
}

/// The name an enum reads from a node's tag. A node that an enum has already
/// read has no tag left to read.
fn enum_tag(tag: Option<&Tag>, tagged_already: bool) -> Option<String> {
	if tagged_already {
		None
	} else {
		tag.and_then(Tag::local_name)
	}
}

impl<'de, 'b, 'a, 'd, P: Policy> SeqAccess<'de> for Items<'b, 'a, 'd, P> {
	type Error = Error;

	fn next_element_seed<T: DeserializeSeed<'de>>(
		&mut self,
		seed: T,
	) -> Result<Option<T::Value>, Error> {
		if self.empty {
			return Ok(None);
		}
		let de = &mut *self.de;
		let (node, _) = de.events.peek()?;
		if matches!(node, Node::SequenceEnd | Node::Void) {
			return Ok(None);
		}
		let index = self.len;
		self.len = self.len.saturating_add(1);
		let mut child = NodeDe::<P>::at(
			&mut *de.events,
			Path::Seq {
				parent: &de.path,
				index,
			},
		);
		seed.deserialize(&mut child).map(Some)
	}
}

impl<'de, 'b, 'a, 'd, P: Policy> MapAccess<'de> for Entries<'b, 'a, 'd, P> {
	type Error = Error;

	fn next_key_seed<K: DeserializeSeed<'de>>(
		&mut self,
		seed: K,
	) -> Result<Option<K::Value>, Error> {
		if self.empty {
			return Ok(None);
		}
		let (node, _) = self.de.events.peek()?;
		if matches!(node, Node::MappingEnd | Node::Void) {
			return Ok(None);
		}
		self.len = self.len.saturating_add(1);
		self.key = match node {
			Node::Scalar { value, .. } => Some(&**value),
			_ => None,
		};
		seed.deserialize(&mut *self.de).map(Some)
	}

	fn next_value_seed<V: DeserializeSeed<'de>>(&mut self, seed: V) -> Result<V::Value, Error> {
		let de = &mut *self.de;
		let path = match self.key {
			Some(key) => Path::Map {
				parent: &de.path,
				key,
			},
			None => Path::Unknown { parent: &de.path },
		};
		let mut child = NodeDe::<P>::at(&mut *de.events, path);
		seed.deserialize(&mut child)
	}
}

impl<'de, 'b, 'a, 'd, P: Policy> EnumAccess<'de> for Variant<'b, 'a, 'd, P> {
	type Error = Error;
	type Variant = NodeDe<'b, 'd, P>;

	fn variant_seed<V: DeserializeSeed<'de>>(
		self,
		seed: V,
	) -> Result<(V::Value, NodeDe<'b, 'd, P>), Error> {
		let Variant { de, name, tag } = self;
		let value = seed.deserialize(StrDeserializer::<Error>::new(&tag))?;
		let child = NodeDe {
			events: &mut *de.events,
			path: de.path,
			in_enum: Some(InEnum { name, tag }),
			policy: PhantomData,
		};
		Ok((value, child))
	}
}

impl<'de, 'a, 'd, P: Policy> VariantAccess<'de> for NodeDe<'a, 'd, P> {
	type Error = Error;

	fn unit_variant(mut self) -> Result<(), Error> {
		<()>::deserialize(&mut self)
	}

	fn newtype_variant_seed<T: DeserializeSeed<'de>>(mut self, seed: T) -> Result<T::Value, Error> {
		seed.deserialize(&mut self)
	}

	fn tuple_variant<V: Visitor<'de>>(
		mut self,
		_len: usize,
		visitor: V,
	) -> Result<V::Value, Error> {
		Deserializer::deserialize_seq(&mut self, visitor)
	}

	fn struct_variant<V: Visitor<'de>>(
		mut self,
		fields: &'static [&'static str],
		visitor: V,
	) -> Result<V::Value, Error> {
		Deserializer::deserialize_struct(&mut self, "", fields, visitor)
	}
}

#[cfg(test)]
#[path = "node_tests.rs"]
mod tests;
