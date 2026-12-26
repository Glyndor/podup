use super::*;
use crate::emit::analyze::Style;
use crate::error::Error;

type Old = yaml_serde::Value;

/// Pass one event to the emitter, and check that it keeps no more than the
/// lookahead it needs.
fn emit(emitter: &mut Emitter, event: Event) -> Result<(), Error> {
	let result = emitter.emit(event);
	assert!(
		emitter.events.len() <= 3,
		"the queue holds {} events",
		emitter.events.len()
	);
	result
}

fn scalar(
	emitter: &mut Emitter,
	value: &str,
	style: Style,
	tag: Option<String>,
) -> Result<(), Error> {
	emit(
		emitter,
		Event::Scalar {
			tag,
			value: value.to_owned(),
			style,
		},
	)
}

/// The events of `value`; `tag` is written before its first event.
fn feed(emitter: &mut Emitter, value: &Old, tag: Option<String>) -> Result<(), Error> {
	match value {
		Old::Null => scalar(emitter, "null", Style::Plain, tag),
		Old::Bool(flag) => scalar(
			emitter,
			if *flag { "true" } else { "false" },
			Style::Plain,
			tag,
		),
		Old::Number(number) => scalar(emitter, &number.to_string(), Style::Plain, tag),
		Old::String(text) => {
			let style = if text.contains('\n') {
				Style::Literal
			} else {
				Style::Any
			};
			scalar(emitter, text, style, tag)
		}
		Old::Sequence(items) => {
			emit(emitter, Event::SequenceStart { tag })?;
			for item in items {
				feed(emitter, item, None)?;
			}
			emit(emitter, Event::SequenceEnd)
		}
		Old::Mapping(entries) => {
			emit(emitter, Event::MappingStart { tag })?;
			for (key, value) in entries.iter() {
				feed(emitter, key, None)?;
				feed(emitter, value, None)?;
			}
			emit(emitter, Event::MappingEnd)
		}
		Old::Tagged(tagged) => feed(emitter, &tagged.value, Some(tagged.tag.to_string())),
	}
}

/// `value` written as one document.
fn write(value: &Old) -> String {
	let mut emitter = Emitter::new();
	emit(&mut emitter, Event::DocumentStart).expect("a document starts");
	feed(&mut emitter, value, None).expect("the value is a valid node");
	emit(&mut emitter, Event::DocumentEnd).expect("the document ends");
	emitter.finish()
}

/// Read `text` with the old library, and check that the layout written from
/// its events is the one the old library writes for the same value.
fn same_as_old(text: &str) {
	let value: Old = yaml_serde::from_str(text).expect("the old reader reads the value");
	let old_text = yaml_serde::to_string(&value).expect("the old library writes the value");
	assert_eq!(write(&value), old_text, "for the value read from {text:?}");
}

/// The error for an event that is out of order: its text and its location,
/// which is the start of the text.
fn refused(err: &Error, problem: &str) {
	assert_eq!(err.to_string(), problem);
	let location = err.location().expect("an emitter error has a location");
	assert_eq!((location.line(), location.column()), (1, 1));
}

#[test]
fn empty_collections_are_written_in_brackets() {
	same_as_old("[]");
	same_as_old("{}");
}

#[test]
fn nested_collections_open_on_the_dash_line() {
	same_as_old("[[a], []]");
	same_as_old("[{k: v}, {}]");
}

#[test]
fn a_sequence_under_a_key_is_not_indented() {
	same_as_old("{k: [a]}");
	same_as_old("{k: {k: v}}");
	same_as_old(r#"{a: [{b: "c\nd\n"}]}"#);
}

#[test]
fn tags_go_before_their_value() {
	same_as_old("{k: !t v}");
	same_as_old("{k: !t [a]}");
	same_as_old("{k: !t {k: v}}");
	same_as_old("!t {k: v}");
	same_as_old("{k: !reset null}");
	same_as_old("[!t [], !t {}, !t [a], !t {a: b}]");
}

#[test]
fn a_key_over_128_bytes_takes_the_question_mark_form() {
	for length in 125..=131 {
		let key = "x".repeat(length);
		same_as_old(&format!("{{{key}: v}}"));
	}
	// Each `é` is two bytes, so 64 of them fit in a simple key and 65 do not.
	for count in [64, 65] {
		let key = "é".repeat(count);
		same_as_old(&format!("{{{key}: v}}"));
	}
}

#[test]
fn a_multiline_key_takes_the_question_mark_form() {
	same_as_old(r#"{"a\nb": v}"#);
	same_as_old(r#"{"a\u2028b": v}"#);
	same_as_old(r#"{"a\tb": v}"#);
	same_as_old(r#"{"": v}"#);
}

#[test]
fn collections_as_keys_are_written_as_the_old_library_writes_them() {
	same_as_old("{? [a] : v}");
	same_as_old("{? {k: v, l: w} : v, x: y}");
	same_as_old("{? [] : a, ? {} : b}");
}

#[test]
fn block_scalars_take_the_indent_of_their_place() {
	same_as_old(r#"{k: "a\n\n"}"#);
	same_as_old(r#""a\n\n""#);
	same_as_old(r#"{k: "a\nb "}"#);
	same_as_old(r#"["a\nb", c]"#);
}

#[test]
fn events_out_of_order_are_refused() {
	let mut emitter = Emitter::new();
	let err =
		scalar(&mut emitter, "a", Style::Plain, None).expect_err("a scalar cannot start a stream");
	refused(&err, "expected DOCUMENT-START or STREAM-END");

	let mut emitter = Emitter::new();
	emit(&mut emitter, Event::DocumentStart).expect("a document starts");
	scalar(&mut emitter, "a", Style::Plain, None).expect("the root scalar is written");
	let err = scalar(&mut emitter, "b", Style::Plain, None)
		.expect_err("a second node cannot follow the root");
	refused(&err, "expected DOCUMENT-END");

	let mut emitter = Emitter::new();
	emit(&mut emitter, Event::DocumentStart).expect("a document starts");
	let err = emit(&mut emitter, Event::MappingEnd)
		.expect_err("a mapping cannot end where a node is expected");
	refused(
		&err,
		"expected SCALAR, SEQUENCE-START, MAPPING-START, or ALIAS",
	);
}

#[test]
fn an_unfinished_document_is_not_handed_out() {
	let mut emitter = Emitter::new();
	emit(&mut emitter, Event::DocumentStart).expect("a document starts");
	emit(&mut emitter, Event::SequenceStart { tag: None }).expect("a sequence starts");
	scalar(&mut emitter, "a", Style::Plain, None).expect("an item is written");
	assert_eq!(emitter.finish(), "");
}

#[test]
fn the_queue_holds_only_the_lookahead() {
	let text: String = (0..1000).map(|i| format!("- k: {i}\n")).collect();
	let value: Old = yaml_serde::from_str(&text).expect("the old reader reads the sequence");
	let old_text = yaml_serde::to_string(&value).expect("the old library writes the sequence");
	assert_eq!(write(&value), old_text);
}

#[test]
fn a_second_document_is_introduced_by_a_marker() {
	let mut emitter = Emitter::new();
	emit(&mut emitter, Event::DocumentStart).expect("a document starts");
	scalar(&mut emitter, "a", Style::Plain, None).expect("a scalar");
	emit(&mut emitter, Event::DocumentEnd).expect("a document ends");
	emit(&mut emitter, Event::DocumentStart).expect("a document starts");
	scalar(&mut emitter, "b", Style::Plain, None).expect("a scalar");
	emit(&mut emitter, Event::DocumentEnd).expect("a document ends");
	assert_eq!(emitter.finish(), "a\n--- b\n");
}

#[test]
fn a_cut_second_document_leaves_the_first_one_alone() {
	let mut emitter = Emitter::new();
	emit(&mut emitter, Event::DocumentStart).expect("a document starts");
	scalar(&mut emitter, "a", Style::Plain, None).expect("a scalar");
	emit(&mut emitter, Event::DocumentEnd).expect("a document ends");
	emit(&mut emitter, Event::DocumentStart).expect("a document starts");
	assert!(emit(&mut emitter, Event::MappingEnd).is_err());
	assert_eq!(emitter.finish(), "a\n");
}
