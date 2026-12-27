//! The documents of a stream as flat lists of nodes. Nothing here recurses and
//! no alias is expanded, so memory stays linear in the input. Follows
//! `yaml_serde`'s `loader.rs`; see `yaml/LICENSE-libyaml`.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects, clippy::expect_used))]

use std::collections::HashMap;

use crate::error::{Error, Mark, TAG_BYTES_LIMIT_EXCEEDED, UNKNOWN_ANCHOR};
use crate::limits::{Budget, Limits};
use crate::parser::{Event, EventKind, Parser, Tag};
use crate::policy::{Policy, Shipped};
use crate::reader::Reader;
use crate::scanner::{ScalarStyle, Scanner};

/// One node of a document, in document order. A collection is two nodes, its
/// start and its end, so a node is never a tree.
#[derive(Clone, Debug)]
pub enum Node {
	/// A reference to the node an anchor names: the id of the anchor.
	Alias(usize),
	/// A scalar, with the text it was written as.
	Scalar {
		tag: Option<Box<Tag>>,
		value: Box<str>,
		style: ScalarStyle,
	},
	/// The start of a sequence.
	SequenceStart { tag: Option<Box<Tag>> },
	/// The end of a sequence.
	SequenceEnd,
	/// The start of a mapping.
	MappingStart { tag: Option<Box<Tag>> },
	/// The end of a mapping.
	MappingEnd,
	/// The only node of a stream that holds no document.
	Void,
}

/// The nodes of one document, the anchors it defines, and the error that
/// stopped it, if one did.
#[derive(Debug, Default)]
pub struct Document {
	events: Vec<(Node, Mark)>,
	/// Anchor id to the index of the node it names.
	targets: Vec<usize>,
	/// Whether a node of the document is an alias, which is what the expansion
	/// count is for.
	pub(crate) aliased: bool,
	error: Option<Error>,
}

impl Document {
	/// The node at `at`, with the mark where it starts.
	pub fn event(&self, at: usize) -> Option<&(Node, Mark)> {
		self.events.get(at)
	}

	/// The number of nodes in the document.
	pub fn len(&self) -> usize {
		self.events.len()
	}

	/// Whether the document holds no node.
	pub fn is_empty(&self) -> bool {
		self.events.is_empty()
	}

	/// The index of the node that anchor `id` names.
	pub fn target(&self, id: usize) -> Option<usize> {
		self.targets.get(id).copied()
	}

	/// The error that stopped the document, if one did.
	pub fn error(&self) -> Option<&Error> {
		self.error.as_ref()
	}
}

/// Reads the documents of a stream one at a time.
#[derive(Debug)]
pub struct Loader<'a> {
	/// `None` once the stream has ended or a document has failed.
	parser: Option<Parser<'a>>,
	/// Whether no document has been returned yet.
	first: bool,
	limits: Limits,
	anchor_id: fn(usize, usize) -> usize,
}

/// How the events of one call ended.
enum Filled {
	/// A document end was read; the stream may go on.
	Document,
	/// The stream end was read, at this mark.
	StreamEnd(Mark),
	/// The parser has no more events.
	Exhausted,
}

impl<'a> Loader<'a> {
	/// A loader over `input`, held to the ceilings of `limits`.
	pub fn new(input: &'a str, limits: Limits) -> Self {
		Self::with_policy::<Shipped>(input, limits)
	}

	pub(crate) fn with_policy<P: Policy>(input: &'a str, limits: Limits) -> Self {
		let scanner = Scanner::with_reader(Reader::with_policy::<P>(input), limits);
		Loader {
			parser: Some(Parser::with_scanner(scanner)),
			first: true,
			limits,
			anchor_id: P::anchor_id,
		}
	}

	/// The next document. A document that holds an error is returned with it,
	/// and there is none after it.
	pub fn next_document(&mut self) -> Option<Document> {
		let mut parser = self.parser.take()?;
		let first = std::mem::replace(&mut self.first, false);
		let mut document = Document::default();
		match self.fill(&mut parser, &mut document) {
			Ok(Filled::Document) => self.parser = Some(parser),
			Ok(Filled::StreamEnd(mark)) => {
				if !first {
					return None;
				}
				if document.events.is_empty() {
					document.events.push((Node::Void, mark));
				}
			}
			Ok(Filled::Exhausted) => return None,
			Err(error) => document.error = Some(error),
		}
		Some(document)
	}

	/// Read events into `document` until its end. Anchors belong to the document
	/// they are read in, so the names are forgotten at each call.
	fn fill(&self, parser: &mut Parser<'a>, document: &mut Document) -> Result<Filled, Error> {
		let mut anchors: HashMap<String, usize> = HashMap::new();
		let mut declared = false;
		let mut tag_bytes = Budget::new(&self.limits);
		while let Some(Event { kind, start, .. }) = parser.next_event()? {
			let (node, anchor) = match kind {
				EventKind::StreamStart => continue,
				EventKind::StreamEnd => return Ok(Filled::StreamEnd(start)),
				EventKind::DocumentStart { tags, .. } => {
					declared = !tags.is_empty();
					continue;
				}
				EventKind::DocumentEnd { .. } => return Ok(Filled::Document),
				EventKind::Alias { anchor } => {
					let id = anchors
						.get(&anchor)
						.copied()
						.ok_or_else(|| Error::value(UNKNOWN_ANCHOR, Some(start)))?;
					(Node::Alias(id), None)
				}
				EventKind::Scalar {
					anchor,
					tag,
					value,
					style,
					..
				} => {
					let tag = boxed(tag, declared, &mut tag_bytes, start)?;
					let value = value.into_boxed_str();
					(Node::Scalar { tag, value, style }, anchor)
				}
				EventKind::SequenceStart { anchor, tag, .. } => {
					let tag = boxed(tag, declared, &mut tag_bytes, start)?;
					(Node::SequenceStart { tag }, anchor)
				}
				EventKind::SequenceEnd => (Node::SequenceEnd, None),
				EventKind::MappingStart { anchor, tag, .. } => {
					let tag = boxed(tag, declared, &mut tag_bytes, start)?;
					(Node::MappingStart { tag }, anchor)
				}
				EventKind::MappingEnd => (Node::MappingEnd, None),
			};
			if let Some(name) = anchor {
				// A name defined again takes the id the policy gives it, so the
				// id it had before may be reused or left behind.
				let id = (self.anchor_id)(anchors.len(), document.targets.len());
				anchors.insert(name, id);
				let index = document.events.len();
				match document.targets.get_mut(id) {
					Some(slot) => *slot = index,
					None => document.targets.push(index),
				}
			}
			document.aliased |= matches!(node, Node::Alias(_));
			document.events.push((node, start));
		}
		Ok(Filled::Exhausted)
	}
}

/// A tag, charged against the byte ceiling when the document declares handles:
/// one declared prefix can be repeated by every node.
fn boxed(
	tag: Option<Tag>,
	charged: bool,
	budget: &mut Budget,
	at: Mark,
) -> Result<Option<Box<Tag>>, Error> {
	let Some(tag) = tag else {
		return Ok(None);
	};
	if charged {
		budget
			.bytes(tag.len())
			.map_err(|_| Error::limit(TAG_BYTES_LIMIT_EXCEEDED, Some(at)))?;
	}
	Ok(Some(Box::new(tag)))
}

#[cfg(test)]
#[path = "document_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "document_nodes_tests.rs"]
mod nodes_tests;
