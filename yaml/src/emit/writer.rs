//! The output text and the cursor the layout rules look at.
//!
//! Adapted from libyaml-rs (`src/emitter.rs`); see `yaml/LICENSE-libyaml`.

pub struct Writer {
	pub(super) out: String,
	/// Characters written on the current line.
	pub(super) column: usize,
	/// `None` before the first block opens (libyaml's -1).
	pub(super) indent: Option<usize>,
	/// The last thing written separates what follows.
	pub(super) whitespace: bool,
	/// Only indentation and block indicators are on the line so far.
	pub(super) indention: bool,
}

impl Default for Writer {
	fn default() -> Self {
		Self::new()
	}
}

impl Writer {
	pub fn new() -> Self {
		Writer {
			out: String::with_capacity(128),
			column: 0,
			indent: None,
			whitespace: true,
			indention: true,
		}
	}

	/// Open a deeper block and return the previous indent, for the caller to
	/// put back when the block closes. An indentless block keeps the indent of
	/// the mapping or sequence it belongs to.
	pub fn increase_indent(&mut self, flow: bool, indentless: bool) -> Option<usize> {
		let previous = self.indent;
		self.indent = match previous {
			None => Some(if flow { 2 } else { 0 }),
			Some(indent) if indentless => Some(indent),
			Some(indent) => Some(indent.saturating_add(2)),
		};
		previous
	}

	pub fn put(&mut self, c: char) {
		self.out.push(c);
		self.column = self.column.saturating_add(1);
	}

	pub fn put_break(&mut self) {
		self.out.push('\n');
		self.column = 0;
	}

	/// Write a line break as it is. Only a line feed moves the cursor to the
	/// start of a line, and the other breaks are written as they are.
	pub fn write_break(&mut self, c: char) {
		if c == '\n' {
			self.put_break();
		} else {
			self.out.push(c);
			self.column = 0;
		}
	}

	/// Start a new line if needed, then indent it to the current indent.
	pub fn write_indent(&mut self) {
		let target = self.indent.unwrap_or(0);
		if !self.indention || self.column > target || (self.column == target && !self.whitespace) {
			self.put_break();
		}
		while self.column < target {
			self.put(' ');
		}
		self.whitespace = true;
		self.indention = true;
	}

	/// Write an indicator such as `:` or `-`. A space goes first when the text
	/// before it does not end in whitespace and the indicator needs one.
	pub fn write_indicator(
		&mut self,
		text: &str,
		need_whitespace: bool,
		is_whitespace: bool,
		is_indention: bool,
	) {
		if need_whitespace && !self.whitespace {
			self.put(' ');
		}
		for c in text.chars() {
			self.put(c);
		}
		self.whitespace = is_whitespace;
		self.indention = self.indention && is_indention;
	}
}
