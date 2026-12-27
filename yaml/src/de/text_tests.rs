//! The text readers compared with `yaml_serde`: the same values and errors for
//! one document, the same documents when iterated, and the same reading of
//! bytes that are not UTF-8.

use std::fmt::{self, Debug, Formatter};

use serde::de::{DeserializeSeed, IgnoredAny, Visitor};
use serde::Deserialize;

use super::{from_slice, from_str, Deserializer};
use crate::error::Error;
use crate::value::Value;

/// The text of a reading: the value's text, or the error's place and text.
fn render<T: Debug>(result: Result<T, Error>) -> String {
	match result {
		Ok(value) => format!("ok {value:?}"),
		Err(error) => format!(
			"err {:?} {error}",
			error
				.location()
				.map(|at| (at.index(), at.line(), at.column()))
		),
	}
}

/// The same text for the library in use.
fn old_render<T: Debug>(result: Result<T, yaml_serde::Error>) -> String {
	match result {
		Ok(value) => format!("ok {value:?}"),
		Err(error) => format!(
			"err {:?} {error}",
			error
				.location()
				.map(|at| (at.index(), at.line(), at.column()))
		),
	}
}

#[derive(Debug, Deserialize)]
// The field is read by the derived `Deserialize` only, which the lint does not count.
#[allow(dead_code)]
struct Record {
	a: u8,
}

#[test]
fn from_str_matches() {
	let inputs = [
		"",
		"a: 1",
		"a: [",
		"a: 1\n---\nb: 2\n",
		"a: 1\n---\n[\n",
		"a: 1\na: 2\n",
	];
	for input in inputs {
		assert_eq!(
			render(from_str::<Value>(input)),
			old_render(yaml_serde::from_str::<yaml_serde::Value>(input)),
			"Value, input {input:?}"
		);
		assert_eq!(
			render(from_str::<Record>(input)),
			old_render(yaml_serde::from_str::<Record>(input)),
			"Record, input {input:?}"
		);
		assert_eq!(
			render(from_str::<IgnoredAny>(input)),
			old_render(yaml_serde::from_str::<IgnoredAny>(input)),
			"IgnoredAny, input {input:?}"
		);
	}
}

#[test]
fn documents_iterate_as_before() {
	for input in ["---\nk: 1\n...\n---\nj: 2\n", "", "a: 1\n"] {
		let ours: Vec<String> = Deserializer::from_str(input)
			.map(|document| render(Value::deserialize(document)))
			.collect();
		let theirs: Vec<String> = yaml_serde::Deserializer::from_str(input)
			.map(|document| old_render(yaml_serde::Value::deserialize(document)))
			.collect();
		assert_eq!(ours, theirs, "input {input:?}");
	}
}

#[test]
fn iteration_ends_after_an_error() {
	// The library in use panics when it is asked for a document after an error,
	// so it is asked only up to its first error. Ours yields that error once and
	// then ends.
	for input in ["a: 1\n---\n[\n", "a: *nope\n"] {
		let ours: Vec<String> = Deserializer::from_str(input)
			.take(3)
			.map(|document| render(Value::deserialize(document)))
			.collect();
		let mut documents = yaml_serde::Deserializer::from_str(input);
		let mut theirs: Vec<String> = Vec::new();
		for _ in 0..3 {
			let Some(document) = documents.next() else {
				break;
			};
			let text = old_render(yaml_serde::Value::deserialize(document));
			let failed = text.starts_with("err");
			theirs.push(text);
			if failed {
				break;
			}
		}
		let last = ours.len().saturating_sub(1);
		assert_eq!(ours.len(), theirs.len(), "input {input:?}");
		assert!(ours[last].starts_with("err"), "input {input:?}: {ours:?}");
		assert!(
			ours[..last].iter().all(|text| text.starts_with("ok")),
			"input {input:?}: {ours:?}"
		);
	}
}

#[test]
fn a_started_iterator_is_not_one_document() {
	let mut ours = Deserializer::from_str("a: 1\n---\n");
	let _ = ours.next();
	let ours = render(Value::deserialize(ours));
	let mut theirs = yaml_serde::Deserializer::from_str("a: 1\n---\n");
	let _ = theirs.next();
	let theirs = old_render(yaml_serde::Value::deserialize(theirs));
	assert_eq!(ours, theirs);
	assert!(
		ours.contains("deserializing from YAML containing more than one document is not supported"),
		"{ours}"
	);
}

#[test]
fn from_slice_reads_bytes() {
	assert_eq!(
		render(from_slice::<Value>(b"a: 1\n")),
		old_render(yaml_serde::from_slice::<yaml_serde::Value>(b"a: 1\n"))
	);
}

#[test]
fn invalid_utf8_is_named_as_before() {
	let inputs: [&[u8]; 7] = [
		b"a: \xff",
		b"a: \xc3",
		b"a: \xc3(",
		b"a: \xc0\xaf",
		b"a: \xed\xa0\x80",
		b"\xff",
		b"a: \xf4\x90\x80\x80",
	];
	for input in inputs {
		assert_eq!(
			render(from_slice::<Value>(input)),
			old_render(yaml_serde::from_slice::<yaml_serde::Value>(input)),
			"input {input:?}"
		);
	}
}

/// The request a seed makes of the node it reads.
#[derive(Clone, Copy, Debug)]
enum Ask {
	Str,
	Ignored,
	Any,
}

/// A seed that makes one request, and returns what the visitor made of it.
struct Seed(Ask);

/// Visits a scalar and says what it was: its text, or a number or unit.
struct Written;

impl Visitor<'_> for Written {
	type Value = String;

	fn expecting(&self, f: &mut Formatter<'_>) -> fmt::Result {
		f.write_str("a scalar")
	}

	fn visit_str<E: serde::de::Error>(self, text: &str) -> Result<String, E> {
		Ok(text.to_owned())
	}

	fn visit_i64<E: serde::de::Error>(self, number: i64) -> Result<String, E> {
		Ok(number.to_string())
	}

	fn visit_u64<E: serde::de::Error>(self, number: u64) -> Result<String, E> {
		Ok(number.to_string())
	}

	fn visit_unit<E: serde::de::Error>(self) -> Result<String, E> {
		Ok("unit".to_owned())
	}
}

impl<'de> DeserializeSeed<'de> for Seed {
	type Value = String;

	fn deserialize<D: serde::Deserializer<'de>>(self, deserializer: D) -> Result<String, D::Error> {
		match self.0 {
			Ask::Str => deserializer.deserialize_str(Written),
			Ask::Ignored => deserializer.deserialize_ignored_any(Written),
			Ask::Any => deserializer.deserialize_any(Written),
		}
	}
}

#[test]
fn seeds_reach_the_document() {
	let cases = [
		("0o644", Ask::Str),
		("420", Ask::Str),
		("x", Ask::Str),
		("0o644", Ask::Ignored),
		("x", Ask::Ignored),
		("420", Ask::Any),
		("x", Ask::Any),
	];
	for (input, ask) in cases {
		let ours = render(Seed(ask).deserialize(Deserializer::from_str(input)));
		let theirs = old_render(Seed(ask).deserialize(yaml_serde::Deserializer::from_str(input)));
		assert_eq!(ours, theirs, "input {input:?}, request {ask:?}");
	}
}

/// Reads a byte string, for a field that asks for bytes.
fn raw<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Vec<u8>, D::Error> {
	deserializer.deserialize_bytes(RawBytes)
}

/// Visits a byte string as the bytes it holds.
struct RawBytes;

impl Visitor<'_> for RawBytes {
	type Value = Vec<u8>;

	fn expecting(&self, f: &mut Formatter<'_>) -> fmt::Result {
		f.write_str("bytes")
	}

	fn visit_bytes<E: serde::de::Error>(self, bytes: &[u8]) -> Result<Vec<u8>, E> {
		Ok(bytes.to_vec())
	}
}

#[derive(Debug, Deserialize)]
// The field is read by the derived `Deserialize` only, which the lint does not count.
#[allow(dead_code)]
struct Holder {
	#[serde(deserialize_with = "raw")]
	data: Vec<u8>,
}

#[test]
fn bytes_are_not_supported() {
	let text = "data: x\n";
	let ours = render(from_str::<Holder>(text));
	assert!(ours.starts_with("err "), "{ours}");
	assert_eq!(ours, old_render(yaml_serde::from_str::<Holder>(text)));
}

#[test]
fn utf8_octets_of_three_and_four_bytes_are_named_as_before() {
	let inputs: [&[u8]; 3] = [b"a: \xe0\x80\x80", b"a: \xe2\x82", b"a: \xf0\x80\x80\x80"];
	for input in inputs {
		assert_eq!(
			render(from_slice::<Value>(input)),
			old_render(yaml_serde::from_slice::<yaml_serde::Value>(input)),
			"input {input:?}"
		);
	}
}

#[test]
fn a_bytes_deserializer_that_is_not_utf8_yields_its_error_once() {
	// The library in use does not end this iteration (it ran over a minute
	// without ending), so the reading is pinned here: one error, then the end.
	let items: Vec<String> = Deserializer::from_slice(b"\xff")
		.take(3)
		.map(|document| render(Value::deserialize(document)))
		.collect();
	assert_eq!(items.len(), 1, "{items:?}");
	assert!(
		items[0].starts_with("err Some((0, ") && items[0].contains("invalid leading UTF-8 octet"),
		"{items:?}"
	);
}
