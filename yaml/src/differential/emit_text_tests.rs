//! The writer's text round trips and the cases of tags and empty names, compared
//! with the library in use where it writes them; the helpers are those of
//! `emit_tests`.

use std::fmt::{self, Display};

use serde::Serialize;
use yaml_serde::value::{Tag, TaggedValue, Value};

use super::corpus::{random_documents, Rng};
use super::emit_tests::{hostile_string, message, new, old, same, Entries, UNDER_A_KEY};
use super::events_corpus::{files, PINNED};
use super::value_mirror::from_old;
use crate::limits::Limits;

/// Enum variants whose name is empty, in the three shapes.
#[derive(Serialize)]
enum EmptyName {
	#[serde(rename = "")]
	Newtype(u8),
	#[serde(rename = "")]
	Tuple(u8, u8),
	#[serde(rename = "")]
	Struct { field: u8 },
}

/// The writer refuses an empty variant name as `to_value` does: no tag `!` is
/// written, which would read back as the bare value.
#[test]
fn an_empty_variant_name_is_refused_by_to_string_as_by_to_value() {
	let refused = Err(("empty YAML tag is not allowed".to_owned(), None));
	assert_eq!(new(&EmptyName::Newtype(1)), refused);
	assert_eq!(new(&EmptyName::Tuple(1, 2)), refused);
	assert_eq!(new(&EmptyName::Struct { field: 1 }), refused);
	let value = crate::ser::to_value(EmptyName::Newtype(1)).map_err(|error| error.to_string());
	assert_eq!(value, Err("empty YAML tag is not allowed".to_owned()));
}

/// A tagged text of two lines, as a value and as a root, is written as the
/// library writes it and reads back as the library reads it.
#[test]
fn a_tagged_multi_line_text_is_written_as_before_and_read_back() {
	let text = Value::Tagged(Box::new(TaggedValue {
		tag: Tag::new("!t"),
		value: Value::String("a\nb".to_owned()),
	}));
	same(&text);
	assert_eq!(new(&text), Ok("!t |-\n  a\n  b\n".to_owned()));
	let entries = [("k", text.clone())];
	same(&Entries(&entries));
	let written = new(&Entries(&entries)).expect("the writer writes the entry");
	assert_eq!(written, "k: !t |-\n  a\n  b\n");
	let theirs = from_old(&yaml_serde::from_str::<Value>(&written).expect("the library reads it"));
	let ours = crate::de::value_from_str(&written, Limits::default()).expect("the reader reads it");
	assert_eq!(ours, theirs);
}

/// A tagged key is refused by both writers at either tag length, so no key
/// reaches the layout that counts the tag's bytes.
#[test]
fn a_tagged_key_is_refused_at_both_lengths_as_before() {
	for length in [126_usize, 127] {
		let key = Value::Tagged(Box::new(TaggedValue {
			tag: Tag::new("!t"),
			value: Value::String("x".repeat(length)),
		}));
		let entries = [(key, "v")];
		same(&Entries(&entries));
		assert_eq!(
			message(old(&Entries(&entries))),
			Some(UNDER_A_KEY.to_owned()),
			"{length} bytes"
		);
	}
}

/// Writes `text` as a root and reads it back as the same string.
fn assert_round_trips(text: &str) {
	let written = match crate::ser_events::to_string(text) {
		Ok(written) => written,
		Err(error) => panic!("{text:?} is not written: {error}"),
	};
	let read = crate::de::value_from_str(&written, Limits::default()).map_err(|e| e.to_string());
	assert_eq!(
		read,
		Ok(crate::value::Value::String(text.to_owned())),
		"{text:?} written as {written:?}"
	);
}

/// Plain text that a reader could type differently reads back as text.
#[test]
fn plain_text_reads_back_as_the_same_text() {
	for text in ["<<", "=", "yes", "2001-12-14", "1:30", "a\u{2028}b"] {
		assert_round_trips(text);
	}
}

/// Every text the writer writes reads back as the same string: the corpus, the
/// pinned texts, generated documents and hostile strings with a fixed seed.
#[test]
fn every_written_text_reads_back_as_the_same_text() {
	let mut texts = files();
	texts.extend(PINNED.iter().map(|text| text.to_string()));
	texts.extend(random_documents(0x5eed_0106, 3_000));
	let mut rng = Rng::new(0x5eed_0107);
	texts.extend((0..5_000).map(|_| hostile_string(&mut rng)));
	for text in &texts {
		assert_round_trips(text);
	}
}

/// A key whose `Display` writes a bang, then a bang and a name: the text `!!x`.
struct BangBang;

impl Display for BangBang {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(formatter, "!")?;
		write!(formatter, "!x")
	}
}

impl Serialize for BangBang {
	fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
		serializer.collect_str(self)
	}
}

#[test]
fn a_key_written_as_two_bangs_is_written_as_before() {
	same(&Entries(&[(BangBang, 1_u8)]));
}

/// A map that declares one entry and writes none.
struct DeclaredOne;

impl Serialize for DeclaredOne {
	fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
		use serde::ser::SerializeMap;
		serializer.serialize_map(Some(1))?.end()
	}
}

#[test]
fn a_map_declared_with_one_entry_and_none_is_written_as_before() {
	same(&DeclaredOne);
}

/// Display writes three pieces: a `!`, then `x`, then `y`.
struct ThreePieces;

impl Display for ThreePieces {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(formatter, "!")?;
		write!(formatter, "x")?;
		write!(formatter, "y")
	}
}

impl Serialize for ThreePieces {
	fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
		serializer.collect_str(self)
	}
}

#[test]
fn a_key_of_three_pieces_with_a_leading_bang_is_written_as_before() {
	same(&Entries(&[(ThreePieces, 1_u8)]));
}

/// A variant whose name starts with a bang is written as a tag, and reads back
/// as the tagged value the library reads.
#[test]
fn a_variant_named_with_a_bang_is_written_and_read_back_as_before() {
	#[derive(Serialize)]
	enum Named {
		#[serde(rename = "!x")]
		V(u8),
	}
	same(&Named::V(1));
	let written = new(&Named::V(1)).expect("the writer writes the variant");
	let ours = crate::de::value_from_str(&written, Limits::default()).map_err(|e| e.to_string());
	let theirs = yaml_serde::from_str::<Value>(&written)
		.map(|value| from_old(&value))
		.map_err(|e| e.to_string());
	assert_eq!(ours, theirs);
}
