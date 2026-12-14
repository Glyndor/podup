//! The text of the fields of a tracing event: what podup writes for one
//! diagnostic, field by field, on a single line.

use std::fmt::Write;

use tracing::field::{Field, Visit};
use tracing::Event;

/// The text of an event's fields: the message as it was written, and every
/// other field as `name=value`, separated by one space, in the order the event
/// declares them.
pub fn fields_text(event: &Event<'_>) -> String {
	let mut visitor = Visitor {
		text: String::new(),
		empty: true,
	};
	event.record(&mut visitor);
	visitor.text
}

/// The visitor that collects the fields of one event into one line of text.
struct Visitor {
	/// The text collected so far.
	text: String,
	/// Whether nothing has been written yet, so that the first field does not
	/// begin with a space.
	empty: bool,
}

impl Visitor {
	/// Begin a field, with a space in front of it when another one was already
	/// written.
	fn start(&mut self) {
		if self.empty {
			self.empty = false;
		} else {
			self.text.push(' ');
		}
	}
}

impl Visit for Visitor {
	/// Write a field as its name and the value's own text.
	fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
		self.start();
		let name = field.name();
		if name == "message" {
			// The message is text podup did not write: it may carry the
			// control characters that drive a terminal, so it goes through the
			// sanitiser.
			let text = format!("{value:?}");
			let _ = write!(self.text, "{}", sanitised(&text));
		} else if let Some(plain) = name.strip_prefix("r#") {
			// A field declared with a raw identifier keeps the name the
			// reader wrote, without the `r#` the compiler needs.
			let _ = write!(self.text, "{plain}={value:?}");
		} else {
			let _ = write!(self.text, "{name}={value:?}");
		}
	}

	/// Write a string field: the message as plain text, every other value as
	/// the text a debug print of it would give.
	fn record_str(&mut self, field: &Field, value: &str) {
		if field.name() == "message" {
			// The message is written as it is, without the quotes a debug
			// print would put around it.
			self.record_debug(field, &format_args!("{value}"));
		} else {
			self.record_debug(field, &value);
		}
	}

	/// Write an error field: the error's own text, and the chain of its
	/// sources when it has one.
	fn record_error(&mut self, field: &Field, value: &(dyn std::error::Error + 'static)) {
		let shown = sanitised(&value.to_string());
		match value.source() {
			None => self.record_debug(field, &format_args!("{shown}")),
			Some(_) => {
				let list = sources(value);
				let name = field.name();
				let name = name.strip_prefix("r#").unwrap_or(name);
				self.record_debug(field, &format_args!("{shown} {}.sources={list}", name));
			}
		}
	}
}

/// The sources of an error, one after the other, as the text between brackets.
fn sources(error: &(dyn std::error::Error + 'static)) -> String {
	let mut texts = Vec::new();
	let mut source = error.source();
	while let Some(current) = source {
		texts.push(sanitised(&current.to_string()));
		source = current.source();
	}
	format!("[{}]", texts.join(", "))
}

/// The text with the control characters that could drive a terminal written
/// out as text, so a name that carries one cannot repaint the reader's
/// screen. The NUL, the carriage return, the line feed and the tab stay as
/// they are, since the layout of a message uses them.
fn sanitised(text: &str) -> String {
	let mut out = String::with_capacity(text.len());
	for c in text.chars() {
		match c {
			'\u{1b}' => out.push_str("\\x1b"),
			'\u{7}' => out.push_str("\\x07"),
			'\u{8}' => out.push_str("\\x08"),
			'\u{c}' => out.push_str("\\x0c"),
			'\u{7f}' => out.push_str("\\x7f"),
			c if ('\u{80}'..='\u{9f}').contains(&c) => {
				let _ = write!(out, "\\u{{{:x}}}", c as u32);
			}
			c => out.push(c),
		}
	}
	out
}

#[cfg(test)]
#[path = "fields_tests.rs"]
mod tests;
