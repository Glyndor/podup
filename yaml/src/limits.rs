//! The ceilings the reader is held to, and the counters that hold it to them.
//!
//! The depth and repetition rules are those of `yaml_serde` (`src/de.rs`); see
//! `yaml/LICENSE-libyaml`.

use crate::error::{
	Error, Mark, EXPANSION_LIMIT_EXCEEDED, RECURSION_LIMIT_EXCEEDED, REPETITION_LIMIT_EXCEEDED,
};

/// The most bytes of a mapping key written without `?`.
pub const SIMPLE_KEY_BYTES: usize = 1024;
/// The most digits of a number in a `%YAML` directive.
pub const VERSION_DIGITS: usize = 9;

/// The ceilings of one read, chosen by the caller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
	/// Nested sequences, mappings and aliases a visitor may enter.
	pub depth: usize,
	/// Aliases that may be followed, per event of the document.
	pub repetition_per_event: usize,
	/// Nesting of `[` and `{`.
	pub flow_depth: Option<usize>,
	/// Alias tokens in one stream: the count is not reset between documents.
	pub aliases: Option<usize>,
	/// Bytes of a document that uses aliases.
	pub alias_document_bytes: Option<usize>,
	/// Nodes charged in a document that holds an alias: the nodes of the value
	/// the aliases build, the document's own included. Each scalar and each
	/// collection is one node, a local tag costs two more, and each alias counts
	/// the nodes it replays.
	pub expanded_nodes: Option<usize>,
	/// Scalar and tag bytes charged in a document that holds an alias: the bytes
	/// of the value the aliases build, the document's own included.
	pub expanded_bytes: Option<usize>,
}

impl Default for Limits {
	/// The ceilings of the library podup used before.
	fn default() -> Self {
		Limits {
			depth: 128,
			repetition_per_event: 100,
			flow_depth: None,
			aliases: None,
			alias_document_bytes: None,
			expanded_nodes: None,
			expanded_bytes: None,
		}
	}
}

impl Limits {
	/// The ceilings for a compose file.
	pub fn compose() -> Self {
		Limits {
			flow_depth: Some(100),
			aliases: Some(1_000),
			alias_document_bytes: Some(512 * 1024),
			expanded_nodes: Some(2_000_000),
			expanded_bytes: Some(16 * 1024 * 1024),
			..Limits::default()
		}
	}
}

/// How deep a visitor may still go.
#[derive(Clone, Copy, Debug)]
pub struct Depth {
	left: usize,
	ceiling: usize,
}

impl Depth {
	/// A counter at the top of a document.
	pub fn new(limits: &Limits) -> Self {
		Depth {
			left: limits.depth,
			ceiling: limits.depth,
		}
	}

	/// Go into the collection or alias that starts at `mark`.
	pub fn enter(&mut self, mark: Mark) -> Result<(), Error> {
		self.left = self
			.left
			.checked_sub(1)
			.ok_or_else(|| Error::limit(RECURSION_LIMIT_EXCEEDED, Some(mark)))?;
		Ok(())
	}

	/// Come back out of what [`Depth::enter`] entered. Without a matching
	/// `enter` this changes nothing: the remaining depth never exceeds the
	/// ceiling the counter was made with.
	pub fn leave(&mut self) {
		self.left = self.left.saturating_add(1).min(self.ceiling);
	}
}

/// How many aliases may still be followed.
#[derive(Clone, Copy, Debug)]
pub struct Jumps {
	left: usize,
}

impl Jumps {
	/// The allowance of a document of `events` events.
	pub fn new(limits: &Limits, events: usize) -> Self {
		Jumps {
			left: events.saturating_mul(limits.repetition_per_event),
		}
	}

	/// Follow one alias.
	pub fn jump(&mut self) -> Result<(), Error> {
		self.left = self
			.left
			.checked_sub(1)
			.ok_or_else(|| Error::limit(REPETITION_LIMIT_EXCEEDED, None))?;
		Ok(())
	}
}

/// What is left of the node and byte ceilings of an expansion.
#[derive(Clone, Copy, Debug)]
pub struct Budget {
	nodes: Option<usize>,
	bytes: Option<usize>,
}

impl Budget {
	/// The whole allowance of `limits`.
	pub fn new(limits: &Limits) -> Self {
		Budget {
			nodes: limits.expanded_nodes,
			bytes: limits.expanded_bytes,
		}
	}

	/// Count one node.
	pub fn node(&mut self) -> Result<(), Error> {
		charge(&mut self.nodes, 1)
	}

	/// Count `count` bytes of a scalar or a tag name.
	pub fn bytes(&mut self, count: usize) -> Result<(), Error> {
		charge(&mut self.bytes, count)
	}

	/// The nodes still allowed, or `None` when there is no ceiling.
	pub fn nodes_left(&self) -> Option<usize> {
		self.nodes
	}
}

fn charge(left: &mut Option<usize>, count: usize) -> Result<(), Error> {
	if let Some(left) = left {
		*left = left
			.checked_sub(count)
			.ok_or_else(|| Error::limit(EXPANSION_LIMIT_EXCEEDED, None))?;
	}
	Ok(())
}

#[cfg(test)]
#[path = "limits_tests.rs"]
mod tests;
