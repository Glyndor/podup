//! The tag handles a document declares with `%TAG`, and the two every document
//! has, and the tags the nodes of a document carry. Follows libyaml's
//! `parser.c`; see `yaml/LICENSE-libyaml`.

use std::collections::hash_map::Entry;
use std::collections::HashMap;
use std::sync::Arc;

/// The handles every document has unless it declares them itself.
const DEFAULTS: [(&str, &str); 2] = [("!", "!"), ("!!", "tag:yaml.org,2002:")];

/// A tag of a node: the prefix its handle stood for, and the suffix that
/// followed the handle. The prefix is shared with the table of the document
/// (an `Arc`), so every node that uses a handle holds one pointer to it, not a
/// copy; the events of a document keep the prefix alive after the table has
/// forgotten it. A verbatim tag has no prefix and holds its whole text as the
/// suffix.
#[derive(Clone, Debug)]
pub struct Tag {
	prefix: Option<Arc<[u8]>>,
	suffix: Vec<u8>,
}

impl Tag {
	/// A verbatim tag: the text is the suffix, and there is no prefix.
	#[cfg(test)]
	pub(crate) fn verbatim(text: &[u8]) -> Self {
		Tag {
			prefix: None,
			suffix: text.to_vec(),
		}
	}

	/// The whole tag as bytes. The bytes are made on request: a tag holds its
	/// parts, and `%XX` escapes may spell bytes that are not UTF-8.
	pub fn to_bytes(&self) -> Vec<u8> {
		self.bytes().copied().collect()
	}

	/// Whether the tag has no text at all. An empty tag is no tag for the
	/// implicit rule: the reference reads a tag whose first byte is NUL, which is
	/// an empty C string, the same way (`parser.c:550`).
	pub fn is_empty(&self) -> bool {
		self.bytes().next().is_none()
	}

	/// Whether the tag is the lone `!`, which makes a plain scalar implicit.
	pub fn is_bang(&self) -> bool {
		self.bytes().eq(b"!".iter())
	}

	/// The length of the whole tag in bytes, found without making it.
	pub fn len(&self) -> usize {
		self.prefix
			.as_ref()
			.map_or(0, |prefix| prefix.len())
			.saturating_add(self.suffix.len())
	}

	/// Whether the whole tag is exactly `text`, found without making it.
	pub fn is(&self, text: &[u8]) -> bool {
		self.bytes().eq(text.iter())
	}

	/// The length of [`Tag::local_name`], found without building it. The prefix
	/// and the suffix each hold whole characters, so they are checked apart.
	pub fn local_name_len(&self) -> Option<usize> {
		if self.bytes().next() != Some(&b'!') {
			return None;
		}
		std::str::from_utf8(self.prefix.as_deref().unwrap_or_default()).ok()?;
		std::str::from_utf8(&self.suffix).ok()?;
		let length = self.len();
		Some(if length == 1 {
			1
		} else {
			length.saturating_sub(1)
		})
	}

	/// The name of a local tag, without its `!`; a lone `!` stays. `None` for a
	/// global tag and for bytes that are not UTF-8. Never empty.
	pub fn local_name(&self) -> Option<String> {
		self.local_name_len()?;
		let mut bytes = self.to_bytes();
		if bytes.len() > 1 {
			bytes.remove(0);
		}
		String::from_utf8(bytes).ok()
	}

	/// The prefix then the suffix, without making a copy.
	fn bytes(&self) -> impl Iterator<Item = &u8> + '_ {
		self.prefix
			.iter()
			.flat_map(|prefix| prefix.iter())
			.chain(self.suffix.iter())
	}

	/// Whether two tags hold the same prefix allocation.
	#[cfg(test)]
	pub(crate) fn shares_prefix_with(&self, other: &Tag) -> bool {
		match (&self.prefix, &other.prefix) {
			(Some(one), Some(other)) => Arc::ptr_eq(one, other),
			_ => false,
		}
	}
}

impl PartialEq for Tag {
	/// Two tags are equal when their whole texts are equal, whatever their
	/// prefixes.
	fn eq(&self, other: &Self) -> bool {
		self.bytes().eq(other.bytes())
	}
}

impl Eq for Tag {}

/// Handle to prefix. A hash table with the standard random seed, so that many
/// directives cost linear time and cannot be made to collide.
#[derive(Clone, Debug, Default)]
pub(crate) struct TagTable {
	prefixes: HashMap<String, Arc<[u8]>>,
}

impl TagTable {
	/// Declare `handle`. `false`, with the table unchanged, when it is already
	/// declared.
	pub(crate) fn declare(&mut self, handle: &str, prefix: &[u8]) -> bool {
		match self.prefixes.entry(handle.to_owned()) {
			Entry::Vacant(slot) => {
				slot.insert(Arc::from(prefix));
				true
			}
			Entry::Occupied(_) => false,
		}
	}

	/// Add the default handles, keeping any the document declared.
	pub(crate) fn add_defaults(&mut self) {
		for (handle, prefix) in DEFAULTS {
			self.declare(handle, prefix.as_bytes());
		}
	}

	/// The whole tag of a tag token. An empty handle means the suffix is the
	/// tag (a verbatim tag, or the lone `!`). `None` for a handle that was not
	/// declared.
	///
	/// The prefix is not copied: the tag takes a clone of the table's `Arc`, so
	/// a node costs its suffix and one pointer however long the prefix is. The
	/// bytes of a whole tag are one `Tag::to_bytes` away.
	pub(crate) fn resolve(&self, handle: &str, suffix: Vec<u8>) -> Option<Tag> {
		if handle.is_empty() {
			return Some(Tag {
				prefix: None,
				suffix,
			});
		}
		let prefix = self.prefixes.get(handle)?;
		Some(Tag {
			prefix: Some(Arc::clone(prefix)),
			suffix,
		})
	}

	/// Forget every handle, at the end of a document. The table is replaced
	/// rather than cleared: `HashMap::clear` walks the whole capacity, so one
	/// document with many directives would make every later one pay for it.
	/// The tags already emitted keep their prefixes.
	pub(crate) fn clear(&mut self) {
		self.prefixes = HashMap::new();
	}
}

#[cfg(test)]
#[path = "tags_tests.rs"]
mod tests;
