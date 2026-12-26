//! Writing YAML: the block layout and the scalar styles of libyaml's emitter.
//!
//! Adapted from libyaml-rs (`src/emitter.rs`); see `yaml/LICENSE-libyaml`.

use std::collections::VecDeque;

use crate::error::{Error, Mark};

pub mod analyze;
pub mod scalar;
pub mod style;
pub mod writer;

use analyze::{analyze, select_style, Style};
use writer::Writer;

/// The longest key, in bytes of its tag and text, that is written on the
/// line of its `:`. A longer key takes the `?` form.
const SIMPLE_KEY_BYTES: usize = 128;

const EXPECTED_DOCUMENT_START: &str = "expected DOCUMENT-START or STREAM-END";
const EXPECTED_DOCUMENT_END: &str = "expected DOCUMENT-END";
const EXPECTED_NODE: &str = "expected SCALAR, SEQUENCE-START, MAPPING-START, or ALIAS";

/// One event of a document. The stream is not framed: there is no start or
/// end of a stream, and a document is written only once it ends.
pub enum Event {
	DocumentStart,
	DocumentEnd,
	Scalar {
		tag: Option<String>,
		value: String,
		style: Style,
	},
	SequenceStart {
		tag: Option<String>,
	},
	SequenceEnd,
	MappingStart {
		tag: Option<String>,
	},
	MappingEnd,
}

/// Where the emitter is in a document. A node that is complete leaves the
/// state it was entered from, so the states of the enclosing nodes wait on
/// `states`.
#[derive(Clone, Copy)]
enum State {
	FirstDocumentStart,
	DocumentStart,
	DocumentContent,
	DocumentEnd,
	EmptySequence,
	EmptyMapping,
	FirstSequenceItem,
	SequenceItem,
	FirstMappingKey,
	MappingKey,
	SimpleValue,
	Value,
}

/// Lays out events as libyaml's emitter does. It keeps only the events it
/// needs to decide a layout: a collection's first entry, and whether a
/// collection is empty.
pub struct Emitter {
	writer: Writer,
	events: VecDeque<Event>,
	state: State,
	states: Vec<State>,
	/// The indent to restore when each open block closes.
	indents: Vec<Option<usize>>,
	mapping_context: bool,
	simple_key_context: bool,
	/// Bytes of the text that belong to complete documents.
	committed: usize,
}

impl Default for Emitter {
	fn default() -> Self {
		Self::new()
	}
}

impl Emitter {
	pub fn new() -> Self {
		Emitter {
			writer: Writer::new(),
			events: VecDeque::new(),
			state: State::FirstDocumentStart,
			states: Vec::new(),
			indents: Vec::new(),
			mapping_context: false,
			simple_key_context: false,
			committed: 0,
		}
	}

	/// Take the next event. Layout waits until the events that decide it are
	/// queued, so a call may lay out earlier events or none.
	pub fn emit(&mut self, event: Event) -> Result<(), Error> {
		self.events.push_back(event);
		while self.ready() {
			let Some(event) = self.events.pop_front() else {
				break;
			};
			self.step(event)?;
		}
		Ok(())
	}

	/// The text of the complete documents. A document that has not ended is
	/// not handed out.
	pub fn finish(self) -> String {
		let mut out = self.writer.out;
		out.truncate(self.committed);
		out
	}

	/// Whether the front event can be laid out now. This is the negation of
	/// libyaml's `yaml_emitter_need_more_events`: a collection waits until
	/// its start and the first event after it are queued, and a document
	/// start waits for one more event, so that an empty document is seen.
	fn ready(&self) -> bool {
		let Some(front) = self.events.front() else {
			return false;
		};
		let accumulate = match front {
			Event::DocumentStart => 1,
			Event::SequenceStart { .. } => 2,
			Event::MappingStart { .. } => 3,
			_ => return true,
		};
		if self.events.len() > accumulate {
			return true;
		}
		let mut level: isize = 0;
		for event in &self.events {
			match event {
				Event::DocumentStart | Event::SequenceStart { .. } | Event::MappingStart { .. } => {
					level = level.saturating_add(1);
				}
				Event::DocumentEnd | Event::SequenceEnd | Event::MappingEnd => {
					level = level.saturating_sub(1);
				}
				Event::Scalar { .. } => {}
			}
			if level == 0 {
				return true;
			}
		}
		false
	}

	/// Lay out one event in the current state.
	fn step(&mut self, event: Event) -> Result<(), Error> {
		match self.state {
			State::FirstDocumentStart | State::DocumentStart => {
				if !matches!(event, Event::DocumentStart) {
					return Err(expected(EXPECTED_DOCUMENT_START));
				}
				// The first document has no `---`: the stream starts with it.
				if matches!(self.state, State::DocumentStart) {
					self.writer.write_indent();
					self.writer.write_indicator("---", true, false, false);
				}
				self.state = State::DocumentContent;
			}
			State::DocumentContent => {
				self.states.push(State::DocumentEnd);
				self.node(event, false, false)?;
			}
			State::DocumentEnd => {
				if !matches!(event, Event::DocumentEnd) {
					return Err(expected(EXPECTED_DOCUMENT_END));
				}
				self.writer.write_indent();
				self.committed = self.writer.out.len();
				self.state = State::DocumentStart;
			}
			State::EmptySequence => {
				if !matches!(event, Event::SequenceEnd) {
					return Err(expected(EXPECTED_NODE));
				}
				self.close_block();
				self.writer.write_indicator("]", false, false, false);
			}
			State::EmptyMapping => {
				if !matches!(event, Event::MappingEnd) {
					return Err(expected(EXPECTED_NODE));
				}
				self.close_block();
				self.writer.write_indicator("}", false, false, false);
			}
			State::FirstSequenceItem | State::SequenceItem => {
				if matches!(self.state, State::FirstSequenceItem) {
					let indentless = self.mapping_context && !self.writer.indention;
					let previous = self.writer.increase_indent(false, indentless);
					self.indents.push(previous);
				}
				if matches!(event, Event::SequenceEnd) {
					self.close_block();
				} else {
					self.writer.write_indent();
					self.writer.write_indicator("-", true, false, true);
					self.states.push(State::SequenceItem);
					self.node(event, false, false)?;
				}
			}
			State::FirstMappingKey | State::MappingKey => {
				if matches!(self.state, State::FirstMappingKey) {
					let previous = self.writer.increase_indent(false, false);
					self.indents.push(previous);
				}
				if matches!(event, Event::MappingEnd) {
					self.close_block();
				} else {
					self.writer.write_indent();
					if self.is_simple_key(&event) {
						self.states.push(State::SimpleValue);
						self.node(event, true, true)?;
					} else {
						self.writer.write_indicator("?", true, false, true);
						self.states.push(State::Value);
						self.node(event, true, false)?;
					}
				}
			}
			State::SimpleValue => {
				self.writer.write_indicator(":", false, false, false);
				self.states.push(State::MappingKey);
				self.node(event, true, false)?;
			}
			State::Value => {
				self.writer.write_indent();
				self.writer.write_indicator(":", true, false, true);
				self.states.push(State::MappingKey);
				self.node(event, true, false)?;
			}
		}
		Ok(())
	}

	/// Lay out a node that starts with `event`. `mapping` and `simple_key`
	/// tell the node whether it is a mapping's entry and a mapping's key.
	fn node(&mut self, event: Event, mapping: bool, simple_key: bool) -> Result<(), Error> {
		self.mapping_context = mapping;
		self.simple_key_context = simple_key;
		match event {
			Event::Scalar { tag, value, style } => {
				let analysis = analyze(&value);
				let style = select_style(style, analysis, value.is_empty(), simple_key);
				if let Some(tag) = &tag {
					self.writer.write_tag(tag);
				}
				let previous = self.writer.increase_indent(true, false);
				match style {
					Style::Literal => self.writer.write_literal(&value),
					Style::SingleQuoted => self.writer.write_single_quoted(&value),
					Style::DoubleQuoted => self.writer.write_double_quoted(&value),
					Style::Plain | Style::Any => self.writer.write_plain(&value),
				}
				self.writer.indent = previous;
				self.pop_state();
			}
			Event::SequenceStart { tag } => {
				if let Some(tag) = &tag {
					self.writer.write_tag(tag);
				}
				if matches!(self.events.front(), Some(Event::SequenceEnd)) {
					self.writer.write_indicator("[", true, true, false);
					let previous = self.writer.increase_indent(true, false);
					self.indents.push(previous);
					self.state = State::EmptySequence;
				} else {
					self.state = State::FirstSequenceItem;
				}
			}
			Event::MappingStart { tag } => {
				if let Some(tag) = &tag {
					self.writer.write_tag(tag);
				}
				if matches!(self.events.front(), Some(Event::MappingEnd)) {
					self.writer.write_indicator("{", true, true, false);
					let previous = self.writer.increase_indent(true, false);
					self.indents.push(previous);
					self.state = State::EmptyMapping;
				} else {
					self.state = State::FirstMappingKey;
				}
			}
			_ => return Err(expected(EXPECTED_NODE)),
		}
		Ok(())
	}

	/// Whether a key is written on the line of its `:`: one line of at most
	/// 128 bytes, counting its tag. An empty collection is one such line.
	fn is_simple_key(&self, event: &Event) -> bool {
		match event {
			Event::Scalar { tag, value, .. } => {
				!analyze(value).multiline
					&& tag_len(tag).saturating_add(value.len()) <= SIMPLE_KEY_BYTES
			}
			Event::SequenceStart { tag } => {
				matches!(self.events.front(), Some(Event::SequenceEnd))
					&& tag_len(tag) <= SIMPLE_KEY_BYTES
			}
			Event::MappingStart { tag } => {
				matches!(self.events.front(), Some(Event::MappingEnd))
					&& tag_len(tag) <= SIMPLE_KEY_BYTES
			}
			_ => false,
		}
	}

	/// Close the innermost block: restore the indent it opened and return to
	/// the state that opened it.
	fn close_block(&mut self) {
		if let Some(previous) = self.indents.pop() {
			self.writer.indent = previous;
		}
		self.pop_state();
	}

	fn pop_state(&mut self) {
		self.state = self.states.pop().unwrap_or(State::DocumentEnd);
	}
}

/// An emitter error. Its location is the start of the text, as libyaml's
/// emitter reports it.
fn expected(problem: &'static str) -> Error {
	Error::syntax(problem, Mark::default(), None)
}

fn tag_len(tag: &Option<String>) -> usize {
	tag.as_ref().map_or(0, String::len)
}

#[cfg(test)]
#[path = "mod_tests.rs"]
mod tests;
