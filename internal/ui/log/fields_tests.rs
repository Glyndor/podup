//! The text of an event's fields: what podup writes for a diagnostic, field
//! by field, on a single line.

use super::*;

use std::sync::{Arc, Mutex};

use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Metadata, Subscriber};

/// A subscriber that keeps the text of every event it receives.
struct Capture(Arc<Mutex<Vec<String>>>);

impl Subscriber for Capture {
	fn enabled(&self, _metadata: &Metadata<'_>) -> bool {
		true
	}

	fn new_span(&self, _attributes: &Attributes<'_>) -> Id {
		Id::from_u64(1)
	}

	fn record(&self, _span: &Id, _values: &Record<'_>) {}

	fn record_follows_from(&self, _span: &Id, _follows: &Id) {}

	fn enter(&self, _span: &Id) {}

	fn exit(&self, _span: &Id) {}

	fn event(&self, event: &Event<'_>) {
		self.0
			.lock()
			.expect("the capture lock")
			.push(fields_text(event));
	}
}

/// The text of the events that `emit` produces, one per line.
fn text_of(emit: impl FnOnce()) -> String {
	let captured = Arc::new(Mutex::new(Vec::new()));
	let subscriber = Capture(captured.clone());
	tracing::subscriber::with_default(subscriber, emit);
	let lines = captured.lock().expect("the capture lock").join("\n");
	lines
}

/// The error at the bottom of a chain: its text carries an escape character.
#[derive(Debug)]
struct Inner;

impl std::fmt::Display for Inner {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		write!(f, "in\x1bner")
	}
}

impl std::error::Error for Inner {}

/// The error in the middle of a chain: its source is the [`Inner`].
#[derive(Debug)]
struct Mid(Inner);

impl std::fmt::Display for Mid {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		write!(f, "mid")
	}
}

impl std::error::Error for Mid {
	fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
		Some(&self.0)
	}
}

/// The error at the top of a chain: its text carries a bell character, and
/// its source is the [`Mid`].
#[derive(Debug)]
struct Outer(Mid);

impl std::fmt::Display for Outer {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		write!(f, "out\x07er")
	}
}

impl std::error::Error for Outer {
	fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
		Some(&self.0)
	}
}

/// An error with no source at all: its text carries a C1 control character.
#[derive(Debug)]
struct Lone;

impl std::fmt::Display for Lone {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		write!(f, "lo\u{9b}ne")
	}
}

impl std::error::Error for Lone {}

/// An event with nothing but a message.
#[test]
fn a_message_alone() {
	assert_eq!(text_of(|| tracing::warn!("hello")), "hello");
}

/// A field written with the display sigil follows the message, without quotes
/// around its value.
#[test]
fn a_display_field_follows_the_message() {
	assert_eq!(
		text_of(|| tracing::warn!(service = %"web", "hello")),
		"hello service=web"
	);
}

/// A field written as a string keeps the quotes a debug print gives it.
#[test]
fn a_string_field_is_quoted() {
	assert_eq!(
		text_of(|| tracing::warn!(service = "web", "hello")),
		"hello service=\"web\""
	);
}

/// A field written with the debug sigil keeps the quotes too.
#[test]
fn a_debug_field_is_quoted() {
	assert_eq!(
		text_of(|| tracing::warn!(service = ?"web", "hello")),
		"hello service=\"web\""
	);
}

/// The numbers and the booleans of an event read as they are written.
#[test]
fn numbers_and_booleans() {
	assert_eq!(
		text_of(|| tracing::warn!(count = 3, ok = true, ratio = 1.5, "hello")),
		"hello count=3 ok=true ratio=1.5"
	);
}

/// An event without a message is only its fields.
#[test]
fn a_field_without_a_message() {
	assert_eq!(text_of(|| tracing::warn!(service = %"web")), "service=web");
}

/// A message with arguments in it reads as it was written.
#[test]
fn a_formatted_message() {
	let name = "db";
	assert_eq!(
		text_of(|| tracing::warn!("hello {name} {}", 7)),
		"hello db 7"
	);
}

/// A field declared with a raw identifier loses the prefix the compiler needs
/// and keeps the name the reader wrote.
#[test]
fn a_raw_identifier_loses_its_prefix() {
	assert_eq!(
		text_of(|| tracing::warn!(r#type = "x", "hello")),
		"hello type=\"x\""
	);
}

/// The fields of an event keep the order the event declares them in, with the
/// message first.
#[test]
fn several_fields_keep_their_order() {
	assert_eq!(
		text_of(|| tracing::warn!(a = %"1", b = %"2", "m {}", 1)),
		"m 1 a=1 b=2"
	);
}

/// The control characters of a message are written out as text, so a name
/// that carries one cannot drive the terminal of the reader.
#[test]
fn the_message_is_sanitised() {
	assert_eq!(
		text_of(|| {
			tracing::warn!(
				"ctl \x1b[2J bel\x07 bs\x08 ff\x0c del\x7f c1\u{9b} nul\0 cr\r nl\n tab\t end"
			)
		}),
		"ctl \\x1b[2J bel\\x07 bs\\x08 ff\\x0c del\\x7f c1\\u{9b} nul\0 cr\r nl\n tab\t end"
	);
}

/// The fields other than the message are left as their own formatting gives
/// them, escapes and all.
#[test]
fn other_fields_are_left_as_formatted() {
	assert_eq!(
		text_of(|| tracing::warn!(service = %"w\x1bb\u{9b}", path = ?"p\x1bq", "msg")),
		"msg service=w\x1bb\u{9b} path=\"p\\u{1b}q\""
	);
}

/// An error with a chain of sources reads as its own text and the list of
/// the sources behind it.
#[test]
fn an_error_with_sources() {
	let outer = Outer(Mid(Inner));
	assert_eq!(
		text_of(|| {
			tracing::warn!(error = &outer as &dyn std::error::Error, "hello");
		}),
		"hello error=out\\x07er error.sources=[mid, in\\x1bner]"
	);
}

/// An error without a source reads as its own text alone.
#[test]
fn an_error_without_a_source() {
	let lone = Lone;
	assert_eq!(
		text_of(|| {
			tracing::warn!(error = &lone as &dyn std::error::Error, "hello");
		}),
		"hello error=lo\\u{9b}ne"
	);
}

/// A field named `message` is a message, and keeps the place the event gave
/// it.
#[test]
fn an_explicit_message_field_keeps_its_place() {
	assert_eq!(
		text_of(|| tracing::warn!(other = 1, message = "explicit")),
		"other=1 explicit"
	);
}

/// The numbers of an event read as they are written, however wide they are.
#[test]
fn wide_numbers() {
	assert_eq!(
		text_of(|| {
			tracing::warn!(
				big = u64::MAX,
				neg = -5i64,
				wide = 170141183460469231731687303715884105727i128,
				"n"
			)
		}),
		"n big=18446744073709551615 neg=-5 wide=170141183460469231731687303715884105727"
	);
}

/// An empty string is still a value, with its quotes.
#[test]
fn an_empty_string_field() {
	assert_eq!(text_of(|| tracing::warn!(empty = "", "e")), "e empty=\"\"");
}

/// The structures of an event read as their own debug print gives them.
#[test]
fn debug_of_structures() {
	assert_eq!(
		text_of(|| tracing::warn!(opt = ?Some(1), list = ?vec![1, 2], "d")),
		"d opt=Some(1) list=[1, 2]"
	);
}

/// An empty message still separates the first field from what comes before it.
#[test]
fn an_empty_message_still_separates_the_field() {
	assert_eq!(
		text_of(|| tracing::warn!(service = %"web", "")),
		" service=web"
	);
}

/// A raw identifier names its error sources without the `r#` prefix.
#[test]
fn a_raw_identifier_names_its_sources_without_the_prefix() {
	let outer = Outer(Mid(Inner));
	assert_eq!(
		text_of(|| {
			tracing::warn!(r#type = &outer as &dyn std::error::Error, "hello");
		}),
		"hello type=out\\x07er type.sources=[mid, in\\x1bner]"
	);
}

/// The escaped control range ends at U+009F, and U+00A0 is written as it is.
#[test]
fn the_escaped_range_ends_at_9f() {
	assert_eq!(
		text_of(|| tracing::warn!("a\u{80}b\u{9f}c\u{a0}d")),
		"a\\u{80}b\\u{9f}c\u{a0}d"
	);
}

/// Characters outside ASCII stay whole next to escaped control characters.
#[test]
fn wide_characters_stay_whole() {
	assert_eq!(text_of(|| tracing::warn!("ñ\x1b🙂 niño")), "ñ\\x1b🙂 niño");
}

/// A string field keeps the escapes its debug print gives it.
#[test]
fn a_string_field_keeps_its_debug_escapes() {
	assert_eq!(
		text_of(|| tracing::warn!(service = "w\u{1b}b", "msg")),
		"msg service=\"w\\u{1b}b\""
	);
}

/// A field that follows an error keeps its separator from the error's text.
#[test]
fn a_field_after_an_error_keeps_its_separator() {
	let lone = Lone;
	assert_eq!(
		text_of(|| {
			tracing::warn!(error = &lone as &dyn std::error::Error, count = 2, "hello");
		}),
		"hello error=lo\\u{9b}ne count=2"
	);
}

/// The control characters outside the escaped set are written as they are.
#[test]
fn the_other_controls_are_left_as_they_are() {
	assert_eq!(
		text_of(|| tracing::warn!("\u{1}x\u{b}y\u{1f}")),
		"\u{1}x\u{b}y\u{1f}"
	);
}
