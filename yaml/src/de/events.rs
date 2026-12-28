//! The cursor that walks the nodes of one document: it reads them in order,
//! follows aliases under the repetition ceiling, and skips values without
//! building them.

use super::count;
use crate::document::{Document, Node};
use crate::error::{Error, Mark, END_OF_STREAM, UNKNOWN_ANCHOR};
use crate::limits::{Budget, Depth, Jumps, Limits};

/// A cursor over the nodes of one document.
#[derive(Debug)]
pub struct Events<'d> {
	document: &'d Document,
	position: usize,
	depth: Depth,
	jumps: Jumps,
	/// The expansion ceilings charged on every node handed out by `read`, or
	/// `None` when the nodes are not an expansion.
	budget: Option<Budget>,
}

impl<'d> Events<'d> {
	/// A cursor at the first node of `document`, held to the ceilings of `limits`.
	pub fn new(document: &'d Document, limits: &Limits) -> Self {
		Events {
			document,
			position: 0,
			depth: Depth::new(limits),
			jumps: Jumps::new(limits, document.len()),
			budget: None,
		}
	}

	/// The same cursor, with every node it hands out charged to `budget`.
	pub fn with_budget(mut self, budget: Budget) -> Self {
		self.budget = Some(budget);
		self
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

	/// Take the next node and move past it. With a budget, the node is charged
	/// as `count` charges it; a refused charge leaves the cursor where it was.
	pub fn read(&mut self) -> Result<(&'d Node, Mark), Error> {
		let event = self.peek()?;
		self.charge(event.0, event.1)?;
		self.position = self.position.saturating_add(1);
		Ok(event)
	}

	/// Take the next node and move past it, without a charge.
	fn skip(&mut self) -> Result<(&'d Node, Mark), Error> {
		let event = self.peek()?;
		self.position = self.position.saturating_add(1);
		Ok(event)
	}

	/// Charge `node` as `count` does. An alias and the end of a collection cost
	/// nothing; the alias is charged by the nodes it replays.
	fn charge(&mut self, node: &Node, mark: Mark) -> Result<(), Error> {
		let Some(budget) = self.budget.as_mut() else {
			return Ok(());
		};
		match node {
			Node::Alias(_) | Node::SequenceEnd | Node::MappingEnd => Ok(()),
			Node::Scalar { tag, value, .. } => {
				count::charge_tag(tag.as_deref(), budget, mark)?;
				count::charge(budget.bytes(value.len()), mark)?;
				count::charge(budget.node(), mark)
			}
			Node::SequenceStart { tag } | Node::MappingStart { tag } => {
				count::charge_tag(tag.as_deref(), budget, mark)?;
				count::charge(budget.node(), mark)
			}
			Node::Void => count::charge(budget.node(), mark),
		}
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
	/// end of the collection they open. The nodes are not charged: skipping is
	/// not an expansion.
	pub fn ignore_any(&mut self) -> Result<(), Error> {
		let mut open: usize = 0;
		loop {
			let (node, _) = self.skip()?;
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

#[cfg(test)]
mod alias_tests;
