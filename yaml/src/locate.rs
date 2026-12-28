//! Finds where a key path is written in a document.
//!
//! A value that has been merged (`<<`, `extends`, an included file) carries no
//! position, so an error raised on it has a key path and no line. The position
//! is looked up again here, in the text the value came from: the walk goes over
//! the nodes of the document as they were written, and takes the place where the
//! last key or item of the path is written.

use crate::document::{Document, Loader, Node};
use crate::error::Mark;
use crate::limits::Limits;

/// How deep a `<<` merge is followed. A merge may name an anchor that merges
/// back into itself, so the walk stops here instead of going round.
const MERGE_DEPTH_LIMIT: usize = 32;

/// One step of a key path: a mapping key, or a sequence index.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
	/// A key of a mapping.
	Key(String),
	/// An item of a sequence, counted from zero.
	Index(usize),
}

/// The place where the value at `steps` is written in `source`, the first
/// document of it. A key gives the mark of the key; an item, the mark of the
/// item. A key that comes from an anchor or a merge gives the place where the
/// anchor writes it. `None` when the path is not in the document, when the text
/// does not read, or when `steps` is empty.
pub fn find(source: &str, steps: &[Step]) -> Option<Mark> {
	if steps.is_empty() {
		return None;
	}
	let document = Loader::new(source, Limits::default()).next_document()?;
	if document.error().is_some() {
		return None;
	}
	let mut at = first_node(&document)?;
	let mut mark = None;
	for step in steps {
		let (found, next) = match step {
			Step::Key(key) => lookup_key(&document, at, key, 0)?,
			Step::Index(index) => lookup_index(&document, at, *index)?,
		};
		mark = Some(found);
		at = next;
	}
	mark
}

/// The index of the root node of the document, skipping the empty document.
fn first_node(document: &Document) -> Option<usize> {
	match document.event(0)?.0 {
		Node::Void => None,
		_ => Some(0),
	}
}

/// The node at `at`, with an alias followed to the node it names.
fn resolve(document: &Document, at: usize) -> Option<usize> {
	match document.event(at)?.0 {
		Node::Alias(id) => document.target(id),
		_ => Some(at),
	}
}

/// The index of the node after the one that starts at `at`, which is the node
/// itself for a scalar or an alias, and the node after its end for a collection.
fn end_of(document: &Document, at: usize) -> Option<usize> {
	let mut depth = 0usize;
	let mut index = at;
	loop {
		match document.event(index)?.0 {
			Node::SequenceStart { .. } | Node::MappingStart { .. } => {
				depth = depth.checked_add(1)?;
			}
			Node::SequenceEnd | Node::MappingEnd => {
				depth = depth.checked_sub(1)?;
			}
			_ => {}
		}
		index = index.checked_add(1)?;
		if depth == 0 {
			return Some(index);
		}
	}
}

/// The text of the scalar at `at`, following an alias.
fn scalar_text(document: &Document, at: usize) -> Option<&str> {
	let node = resolve(document, at)?;
	match &document.event(node)?.0 {
		Node::Scalar { value, .. } => Some(value),
		_ => None,
	}
}

/// The mark the node at `at` starts at.
fn mark_at(document: &Document, at: usize) -> Option<Mark> {
	document.event(at).map(|(_, mark)| *mark)
}

/// The place of `key` in the mapping at `at`, with the index of its value. An
/// explicit key wins, and the last one written wins; a key that no explicit key
/// gives is looked up in the mappings the `<<` keys merge.
fn lookup_key(document: &Document, at: usize, key: &str, depth: usize) -> Option<(Mark, usize)> {
	if depth > MERGE_DEPTH_LIMIT {
		return None;
	}
	let mapping = resolve(document, at)?;
	if !matches!(document.event(mapping)?.0, Node::MappingStart { .. }) {
		return None;
	}
	let mut found = None;
	let mut merges = Vec::new();
	let mut entry = mapping.checked_add(1)?;
	while !matches!(document.event(entry)?.0, Node::MappingEnd) {
		let value = end_of(document, entry)?;
		let next = end_of(document, value)?;
		match scalar_text(document, entry) {
			Some(name) if name == key => {
				found = Some((mark_at(document, entry)?, value));
			}
			Some("<<") => merges.push(value),
			_ => {}
		}
		entry = next;
	}
	if found.is_some() {
		return found;
	}
	let depth = depth.checked_add(1)?;
	for merge in merges {
		let sources = resolve(document, merge)?;
		let found = match document.event(sources)?.0 {
			Node::MappingStart { .. } => lookup_key(document, sources, key, depth),
			Node::SequenceStart { .. } => lookup_in_merge_list(document, sources, key, depth),
			_ => None,
		};
		if found.is_some() {
			return found;
		}
	}
	None
}

/// The place of `key` in the first mapping of a `<<` list that has it.
fn lookup_in_merge_list(
	document: &Document,
	sequence: usize,
	key: &str,
	depth: usize,
) -> Option<(Mark, usize)> {
	let mut item = sequence.checked_add(1)?;
	while !matches!(document.event(item)?.0, Node::SequenceEnd) {
		if let Some(found) = lookup_key(document, item, key, depth) {
			return Some(found);
		}
		item = end_of(document, item)?;
	}
	None
}

/// The place of item `index` in the sequence at `at`, with the index of the
/// item.
fn lookup_index(document: &Document, at: usize, index: usize) -> Option<(Mark, usize)> {
	let sequence = resolve(document, at)?;
	if !matches!(document.event(sequence)?.0, Node::SequenceStart { .. }) {
		return None;
	}
	let mut item = sequence.checked_add(1)?;
	let mut position = 0usize;
	while !matches!(document.event(item)?.0, Node::SequenceEnd) {
		if position == index {
			return Some((mark_at(document, item)?, item));
		}
		position = position.checked_add(1)?;
		item = end_of(document, item)?;
	}
	None
}

#[cfg(test)]
#[path = "locate_tests.rs"]
mod tests;
