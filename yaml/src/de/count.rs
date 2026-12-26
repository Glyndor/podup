//! A traversal that charges every node and byte an alias replay would build,
//! without building any of them. The ceilings of the expansion are checked on
//! these counts, so a document that would exceed them is refused before its
//! expansion is made.

use super::events::Events;
use crate::document::Node;
use crate::error::{Error, Kind, Mark, END_OF_STREAM, EXPANSION_LIMIT_EXCEEDED};
use crate::limits::Budget;
use crate::parser::Tag;

/// Count the value at the cursor, and every node its replays would build.
pub fn count(events: &mut Events<'_>, budget: &mut Budget) -> Result<(), Error> {
	let (node, mark) = events.read()?;
	match node {
		Node::Alias(id) => events.replay(*id, |events| count(events, budget)),
		Node::Scalar { tag, value, .. } => {
			charge_tag(tag.as_deref(), budget, mark)?;
			charge(budget.bytes(value.len()), mark)?;
			charge(budget.node(), mark)
		}
		Node::SequenceStart { tag } | Node::MappingStart { tag } => {
			charge_tag(tag.as_deref(), budget, mark)?;
			// The depth is entered before anything below it is visited.
			events.enter(mark)?;
			charge(budget.node(), mark)?;
			while !matches!(events.peek()?.0, Node::SequenceEnd | Node::MappingEnd) {
				count(events, budget)?;
			}
			events.leave();
			events.read()?;
			Ok(())
		}
		Node::Void => charge(budget.node(), mark),
		Node::SequenceEnd | Node::MappingEnd => Err(Error::value(END_OF_STREAM, Some(mark))),
	}
}

/// Whether `error` is the refusal of the expansion ceiling.
pub fn is_expansion_limit(error: &Error) -> bool {
	error.kind() == Kind::Limit && error.to_string().starts_with(EXPANSION_LIMIT_EXCEEDED)
}

/// A refused charge, reported at the node that asked for it.
pub(super) fn charge(result: Result<(), Error>, at: Mark) -> Result<(), Error> {
	result.map_err(|_| Error::limit(EXPANSION_LIMIT_EXCEEDED, Some(at)))
}

/// A local tag costs two nodes and its name; a global tag costs nothing.
pub(super) fn charge_tag(tag: Option<&Tag>, budget: &mut Budget, at: Mark) -> Result<(), Error> {
	if let Some(len) = tag.and_then(Tag::local_name_len) {
		charge(budget.node(), at)?;
		charge(budget.bytes(len), at)?;
		charge(budget.node(), at)?;
	}
	Ok(())
}

#[cfg(test)]
#[path = "count_tests.rs"]
mod tests;
