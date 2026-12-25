//! The cursor that walks the nodes of one document: it reads them in order,
//! follows aliases under the repetition ceiling, and skips values without
//! building them.

use crate::document::{Document, Node};
use crate::error::{Error, Mark, END_OF_STREAM, UNKNOWN_ANCHOR};
use crate::limits::{Depth, Jumps, Limits};

/// A cursor over the nodes of one document.
#[derive(Debug)]
pub struct Events<'d> {
	document: &'d Document,
	position: usize,
	depth: Depth,
	jumps: Jumps,
}

impl<'d> Events<'d> {
	/// A cursor at the first node of `document`, held to the ceilings of `limits`.
	pub fn new(document: &'d Document, limits: &Limits) -> Self {
		Events {
			document,
			position: 0,
			depth: Depth::new(limits),
			jumps: Jumps::new(limits, document.len()),
		}
	}

	/// The next node and where it starts, without moving past it. Past the last
	/// node the error stored with the document is given, or the end of input.
	pub fn peek(&self) -> Result<(&'d Node, Mark), Error> {
		let document = self.document;
		match document.event(self.position) {
			Some((node, mark)) => Ok((node, *mark)),
			None => Err(document
				.error()
				.cloned()
				.unwrap_or_else(|| Error::value(END_OF_STREAM, None))),
		}
	}

	/// Take the next node and move past it.
	pub fn read(&mut self) -> Result<(&'d Node, Mark), Error> {
		let event = self.peek()?;
		self.position = self.position.saturating_add(1);
		Ok(event)
	}

	/// Go into the collection or alias that starts at `mark`.
	pub fn enter(&mut self, mark: Mark) -> Result<(), Error> {
		self.depth.enter(mark)
	}

	/// Come back out of the collection that [`Events::enter`] entered.
	pub fn leave(&mut self) {
		self.depth.leave();
	}

	/// Visit the node that anchor `id` names, then return to the cursor. Each
	/// replay takes one of the allowance; a jump does not change the depth.
	pub fn replay<T>(
		&mut self,
		id: usize,
		visit: impl FnOnce(&mut Self) -> Result<T, Error>,
	) -> Result<T, Error> {
		self.jumps.jump()?;
		let target = self
			.document
			.target(id)
			.ok_or_else(|| Error::value(UNKNOWN_ANCHOR, None))?;
		let back = std::mem::replace(&mut self.position, target);
		let result = visit(self);
		self.position = back;
		result
	}

	/// Move past the next value, whatever it is, without building it. Nothing
	/// is recursed into and no alias is followed: the nodes are counted to the
	/// end of the collection they open.
	pub fn ignore_any(&mut self) -> Result<(), Error> {
		let mut open: usize = 0;
		loop {
			let (node, _) = self.read()?;
			match node {
				Node::SequenceStart { .. } | Node::MappingStart { .. } => {
					open = open.saturating_add(1);
				}
				Node::SequenceEnd | Node::MappingEnd => {
					open = open.saturating_sub(1);
				}
				_ => {}
			}
			if open == 0 {
				return Ok(());
			}
		}
	}
}

#[cfg(test)]
#[path = "events_tests.rs"]
mod tests;
