//! The events of the parser against the values of the library in use: the
//! syntax errors with their place, and the shape of each document that has no
//! alias and no tag. The library exposes no events, so only these are compared.

use std::io::Write;

use serde::Deserialize;
use yaml_serde::Value;

use super::corpus::random_documents;
use super::events_corpus::{files, structured, PINNED};
use super::kind_of;
use crate::error::Error;
use crate::legacy::Legacy;
use crate::limits::Limits;
use crate::parser::{EventKind, Parser, State, Tag};
use crate::reader::Reader;
use crate::resolve::plain_with;
use crate::scanner::{ScalarStyle, Scanner};

/// What the comparison of one input found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Outcome {
	/// Both refuse the input at the same place, with the same message.
	Errors,
	/// Both load every document, and the shapes are the same.
	Shapes,
	/// The library refused a value, not the syntax, after the same documents.
	ValueLevel,
}

/// Our side: one entry per document read, `None` for a document that has an
/// alias or a tag, the error that ended the stream, and the state the parser
/// was in when it produced that error.
struct Ours {
	docs: Vec<Option<String>>,
	error: Option<Error>,
	state: Option<State>,
}

/// The events of `input` as one shape per document.
fn ours(input: &str) -> Ours {
	let reader = Reader::with_policy::<Legacy>(input);
	let mut parser = Parser::with_scanner(Scanner::with_reader(reader, Limits::default()));
	let mut out = Ours {
		docs: Vec::new(),
		error: None,
		state: None,
	};
	let mut text = String::new();
	let mut comparable = false;
	loop {
		let state = parser.state;
		let event = match parser.next_event() {
			Ok(Some(event)) => event,
			Ok(None) => return out,
			Err(error) => {
				out.error = Some(error);
				out.state = Some(state);
				return out;
			}
		};
		match event.kind {
			EventKind::DocumentStart { .. } => {
				text.clear();
				comparable = true;
			}
			EventKind::DocumentEnd { .. } => {
				out.docs.push(comparable.then(|| std::mem::take(&mut text)));
			}
			EventKind::Alias { .. } => comparable = false,
			EventKind::SequenceStart { tag, .. } => {
				note_tag(tag.as_ref(), &mut comparable, &mut text);
				text.push('[');
			}
			EventKind::SequenceEnd => text.push(']'),
			EventKind::MappingStart { tag, .. } => {
				note_tag(tag.as_ref(), &mut comparable, &mut text);
				text.push('{');
			}
			EventKind::MappingEnd => text.push('}'),
			EventKind::Scalar {
				tag, value, style, ..
			} => {
				note_tag(tag.as_ref(), &mut comparable, &mut text);
				let shape = if style == ScalarStyle::Plain {
					kind_of(plain_with::<Legacy>(&value))
				} else {
					format!("str {value:?}")
				};
				text.push_str(&shape);
				text.push(';');
			}
			_ => {}
		}
	}
}

/// The tag as the library shows it in a `TaggedValue`. The library keeps a tag
/// without its leading `!` and prints one back, so the lone `!` shows as `!!`.
fn tag_key(bytes: &[u8]) -> String {
	if bytes == b"!" {
		"!!".to_owned()
	} else {
		String::from_utf8_lossy(bytes).into_owned()
	}
}

/// Note a tag of a node. A tag that begins with `!` is shown by the library, as
/// a `TaggedValue` before the node's shape. Any other tag is resolved or cut away
/// by the library (`!!str` becomes a plain string), so the document is not
/// compared.
fn note_tag(tag: Option<&Tag>, comparable: &mut bool, text: &mut String) {
	let Some(tag) = tag else { return };
	let bytes = tag.to_bytes();
	if bytes.first() == Some(&b'!') {
		text.push_str(&format!("tagged {};", tag_key(&bytes)));
	} else {
		*comparable = false;
	}
}

/// A value as one line: its kind and its contents, mapping keys included.
fn shape(value: &Value, out: &mut String) {
	match value {
		Value::Null => out.push_str("null;"),
		Value::Bool(b) => out.push_str(&format!("bool {b};")),
		Value::Number(n) if n.is_f64() => {
			out.push_str(&format!("float {:?};", n.as_f64().expect("a float")));
		}
		Value::Number(n) => out.push_str(&format!("int {n};")),
		Value::String(s) => out.push_str(&format!("str {s:?};")),
		Value::Sequence(items) => {
			out.push('[');
			for item in items {
				shape(item, out);
			}
			out.push(']');
		}
		Value::Mapping(map) => {
			out.push('{');
			for (key, value) in map {
				shape(key, out);
				shape(value, out);
			}
			out.push('}');
		}
		Value::Tagged(tagged) => {
			out.push_str(&format!("tagged {};", tagged.tag));
			shape(&tagged.value, out);
		}
	}
}

/// The library's documents as shapes, and the error that stopped them, if any.
/// The walk returns at the first error: after a syntax error the document
/// iterator repeats the same error forever.
fn theirs(input: &str) -> (Vec<String>, Option<yaml_serde::Error>) {
	let mut docs = Vec::new();
	for document in yaml_serde::Deserializer::from_str(input) {
		match Value::deserialize(document) {
			Ok(value) => {
				let mut out = String::new();
				shape(&value, &mut out);
				docs.push(out);
			}
			Err(error) => return (docs, Some(error)),
		}
	}
	(docs, None)
}

/// Whether the library refused a value, not the syntax of the text.
fn value_level(message: &str) -> bool {
	[
		"duplicate entry",
		"unknown anchor",
		"recursion limit exceeded",
		"repetition limit exceeded",
		"invalid type",
		"invalid value",
	]
	.iter()
	.any(|needle| message.contains(needle))
}

/// Whether every document we read has the shape the library gives it. A document
/// that has an alias or a tag is not compared.
fn shapes_agree(ours: &[Option<String>], theirs: &[String]) -> bool {
	ours.iter()
		.zip(theirs)
		.all(|(ours, theirs)| ours.as_ref().is_none_or(|ours| ours == theirs))
}

/// One line of the run's report, on stderr. A closed stream is not a failure of
/// the comparison, so the write result is not checked.
fn report(line: &str) {
	let _ = writeln!(std::io::stderr().lock(), "{line}");
}

/// Stop the test on a difference, with both sides.
fn disagree(
	input: &str,
	ours: &Ours,
	theirs: &[String],
	theirs_error: Option<&yaml_serde::Error>,
) -> ! {
	panic!(
		"the parser and the library disagree on {input:?}\n  ours docs: {:?}\n  ours error: {:?}\n  ours state: {:?}\n  theirs docs: {theirs:?}\n  theirs error: {:?}",
		ours.docs,
		ours.error.as_ref().map(ToString::to_string),
		ours.state,
		theirs_error.map(ToString::to_string),
	)
}

/// Compare one input, and stop the test when the two sides differ.
fn compare(input: &str) -> Outcome {
	let mut ours = ours(input);
	if ours.docs.is_empty() && ours.error.is_none() {
		ours.docs.push(Some("null;".to_owned()));
	}
	let (theirs_docs, theirs_error) = theirs(input);
	match &ours.error {
		Some(error) => {
			let Some(theirs_error) = &theirs_error else {
				disagree(input, &ours, &theirs_docs, None);
			};
			let theirs_place = theirs_error
				.location()
				.map(|at| (at.index(), at.line(), at.column()));
			let our_place = error
				.location()
				.map(|at| (at.index(), at.line(), at.column()));
			let same_place =
				theirs_error.to_string() == error.to_string() && theirs_place == our_place;
			if same_place {
				if theirs_docs.len() == ours.docs.len() && shapes_agree(&ours.docs, &theirs_docs) {
					return Outcome::Errors;
				}
				disagree(input, &ours, &theirs_docs, Some(theirs_error));
			}
			if value_level(&theirs_error.to_string()) && theirs_docs.len() <= ours.docs.len() {
				return Outcome::ValueLevel;
			}
			disagree(input, &ours, &theirs_docs, Some(theirs_error));
		}
		None => {
			if let Some(theirs_error) = &theirs_error {
				if value_level(&theirs_error.to_string()) {
					return Outcome::ValueLevel;
				}
				disagree(input, &ours, &theirs_docs, Some(theirs_error));
			}
			if theirs_docs.len() == ours.docs.len() && shapes_agree(&ours.docs, &theirs_docs) {
				return Outcome::Shapes;
			}
			disagree(input, &ours, &theirs_docs, None);
		}
	}
}

#[test]
fn the_pinned_positions_agree() {
	let mut inputs: Vec<String> = PINNED.iter().map(|input| (*input).to_owned()).collect();
	inputs.push(format!("{}: 1\n", "x".repeat(1100)));
	for depth in [127, 128, 129] {
		inputs.push(format!("a: {}{}\n", "[".repeat(depth), "]".repeat(depth)));
	}
	for input in &inputs {
		compare(input);
	}
}

#[test]
fn the_repository_files_agree() {
	let texts = files();
	assert!(texts.len() >= 10, "only {} files were read", texts.len());
	for text in &texts {
		compare(text);
	}
	report(&format!("repository files read: {}", texts.len()));
}

#[test]
fn generated_documents_agree() {
	let (mut errors, mut shapes, mut value_level_count, mut compared) =
		(0_usize, 0_usize, 0_usize, 0_usize);
	for document in structured(0x5eed_0005, 20_000) {
		match compare(&document) {
			Outcome::Errors => errors += 1,
			Outcome::Shapes => {
				shapes += 1;
				compared += ours(&document).docs.iter().flatten().count();
			}
			Outcome::ValueLevel => value_level_count += 1,
		}
	}
	report(&format!(
		"structured: Errors {errors}, Shapes {shapes}, ValueLevel {value_level_count}, documents whose shape was compared {compared}"
	));
	assert!(errors > 1_000, "only {errors} Errors");
	assert!(shapes > 500, "only {shapes} Shapes");
}

#[test]
fn generated_character_documents_agree() {
	let (mut errors, mut shapes, mut value_level_count) = (0_usize, 0_usize, 0_usize);
	for document in random_documents(0x5eed_0006, 3_000) {
		match compare(&document) {
			Outcome::Errors => errors += 1,
			Outcome::Shapes => shapes += 1,
			Outcome::ValueLevel => value_level_count += 1,
		}
	}
	report(&format!(
		"characters: Errors {errors}, Shapes {shapes}, ValueLevel {value_level_count}"
	));
}

/// The generated documents of a seed are the same on every run, so a difference
/// the comparison finds can be replayed: the total and the first three documents
/// are pinned.
#[test]
fn structured_is_the_same_on_every_run() {
	let docs = structured(0x5eed_0005, 100);
	assert_eq!(docs, structured(0x5eed_0005, 100));
	assert_eq!(docs.len(), 100);
	assert_eq!(docs.iter().map(String::len).sum::<usize>(), 2010);
	assert_eq!(docs[0], "{'s'! ---!  :..., a");
	assert_eq!(docs[1], "}\n  \"q\":{!e!s !e!s   \n\n  \n|\n");
	assert_eq!(docs[2], ", &x }b");
}

/// The generator has no folded scalar (`>`), so the folded styles are compared
/// here by hand: the library and we agree on the shape of each.
#[test]
fn the_folded_scalars_agree() {
	for input in [
		"a: >\n x\n y\n",
		"- >-\n  x\n  y\n",
		"a: >+\n  x\n\n",
		"b: >\n  x\n\n  y\n",
	] {
		assert_eq!(compare(input), Outcome::Shapes, "{input:?}");
	}
}
