use std::sync::{Arc, Mutex};

use tracing::level_filters::LevelFilter;
use tracing::span;
use tracing::{Event, Metadata, Subscriber};

use super::{fields_text, LogFilter};

/// Builds the line of one event from its metadata and the text of its fields.
/// The result is written as it is, so it carries its own line feed.
pub type LineFormat = fn(&Metadata<'_>, &str) -> String;

/// Where the lines go.
#[derive(Debug, Clone)]
pub enum Sink {
	/// The standard error of the process, one write per line.
	Stderr,
	/// A function of the caller's, for an output the library does not write
	/// itself, such as the output a test harness captures. It may be called
	/// from several threads at once.
	Handler(fn(&str)),
	/// A buffer a test reads back.
	Buffer(Arc<Mutex<Vec<u8>>>),
}

/// The subscriber behind podup's diagnostics. It shows the events the filter
/// allows, one line each, and ignores spans.
#[derive(Debug)]
pub struct LineSubscriber {
	filter: LogFilter,
	format: LineFormat,
	sink: Sink,
}

impl LineSubscriber {
	/// Creates a subscriber that keeps the events `filter` allows, builds each
	/// line with `format` and writes it to `sink`.
	pub fn new(filter: LogFilter, format: LineFormat, sink: Sink) -> Self {
		Self {
			filter,
			format,
			sink,
		}
	}
}

/// The line a test reads: the level right-aligned in five columns, the
/// target, a colon, then the fields.
pub fn plain_line(metadata: &Metadata<'_>, fields: &str) -> String {
	format!(
		"{:>5} {}: {}\n",
		metadata.level(),
		metadata.target(),
		fields
	)
}

/// The subscriber a unit test installs to read what a piece of code logs. It
/// keeps INFO and above and writes each line with `plain_line` into `buffer`.
pub fn capture(buffer: Arc<Mutex<Vec<u8>>>) -> LineSubscriber {
	LineSubscriber::new(
		LogFilter::from_env_value(None, "info"),
		plain_line,
		Sink::Buffer(buffer),
	)
}

/// Writes one finished line to the sink.
fn write_line(sink: &Sink, line: &str) {
	match sink {
		Sink::Stderr => {
			// What a failed write does is kept as it was. The writer this
			// one replaces reported a failed write with a print to standard
			// error, and that print failed too: on a closed pipe the process
			// ended quietly with success, and on any other refusal, a full
			// device for one, it panicked. `write_err` ends the process
			// quietly on a closed pipe, as every other write of the command
			// does, and the panic below keeps the second case.
			//
			// The line is written on the thread that emits it, as it was
			// before and as every other line of the command is: a
			// diagnostic is never dropped, and a reader that stops reading
			// holds the command at its next write, whichever stream that
			// is. `tests/cli/surface/cli_diagnostics/broken_stderr.rs` pins
			// the two failures.
			if let Err(error) = crate::ui::print::write_err(format_args!("{line}")) {
				panic!("failed printing to stderr: {error}");
			}
		}
		Sink::Handler(handler) => handler(line),
		Sink::Buffer(buffer) => {
			// A panic elsewhere while the lock was held does not lose the
			// lines that follow.
			let mut bytes = buffer
				.lock()
				.unwrap_or_else(|poisoned| poisoned.into_inner());
			bytes.extend_from_slice(line.as_bytes());
		}
	}
}

impl Subscriber for LineSubscriber {
	fn enabled(&self, metadata: &Metadata<'_>) -> bool {
		if !metadata.is_event() {
			return false;
		}
		self.filter
			.enabled(metadata.level(), metadata.target(), &|name| {
				metadata.fields().field(name).is_some()
			})
	}

	fn max_level_hint(&self) -> Option<LevelFilter> {
		Some(self.filter.max_level())
	}

	fn new_span(&self, _: &span::Attributes<'_>) -> span::Id {
		span::Id::from_u64(1)
	}

	fn record(&self, _: &span::Id, _: &span::Record<'_>) {}

	fn record_follows_from(&self, _: &span::Id, _: &span::Id) {}

	fn event(&self, event: &Event<'_>) {
		let line = (self.format)(event.metadata(), &fields_text(event));
		write_line(&self.sink, &line);
	}

	fn enter(&self, _: &span::Id) {}

	fn exit(&self, _: &span::Id) {}
}

#[cfg(test)]
#[path = "subscriber_tests.rs"]
mod tests;
