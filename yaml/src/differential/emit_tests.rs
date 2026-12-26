//! The text that `ser_events::to_string` writes, compared byte for byte with
//! the library in use, and the errors of both. The values are the library's
//! own types, or small types written here by hand: the crate has no derive.

use std::collections::BTreeMap;
use std::fmt::{self, Display};

use serde::ser::{
	SerializeMap, SerializeSeq, SerializeStruct, SerializeStructVariant, SerializeTupleVariant,
};
use serde::Serialize;
use yaml_serde::value::{Tag, TaggedValue, Value};

use super::corpus::{random_documents, Rng};
use super::events_corpus::{files, structured, PINNED};
use super::value_generate::value;
use super::value_mirror::from_old;
use crate::limits::Limits;

type Outcome = Result<String, (String, Option<(usize, usize)>)>;

pub(super) fn old<T: ?Sized + Serialize>(v: &T) -> Outcome {
	yaml_serde::to_string(v).map_err(|error| {
		let place = error.location().map(|l| (l.line(), l.column()));
		(error.to_string(), place)
	})
}

pub(super) fn new<T: ?Sized + Serialize>(v: &T) -> Outcome {
	crate::ser_events::to_string(v).map_err(|error| {
		let place = error.location().map(|l| (l.line(), l.column()));
		(error.to_string(), place)
	})
}

pub(super) fn same<T: ?Sized + Serialize>(v: &T) {
	assert_eq!(new(v), old(v));
}

pub(super) fn message(outcome: Outcome) -> Option<String> {
	outcome.err().map(|(text, _)| text)
}

const NESTED_ENUM: &str = "serializing nested enums in YAML is not supported yet";
pub(super) const UNDER_A_KEY: &str = "expected DOCUMENT-START or STREAM-END";

/// A mapping written from a slice of entries, in order. One entry is a
/// mapping that may be a tagged value, so it takes the same path as a map.
pub(super) struct Entries<'a, K, V>(pub(super) &'a [(K, V)]);

impl<K: Serialize, V: Serialize> Serialize for Entries<'_, K, V> {
	fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
		let mut map = serializer.serialize_map(Some(self.0.len()))?;
		for (key, value) in self.0 {
			map.serialize_entry(key, value)?;
		}
		map.end()
	}
}

/// A sequence written from a slice, in order.
struct Sequence<'a, T>(&'a [T]);

impl<T: Serialize> Serialize for Sequence<'_, T> {
	fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
		let mut seq = serializer.serialize_seq(Some(self.0.len()))?;
		for item in self.0 {
			seq.serialize_element(item)?;
		}
		seq.end()
	}
}

/// A value that writes itself through `collect_str`, as the library's tags do.
struct Through<'a, T: ?Sized + Display>(&'a T);

impl<T: ?Sized + Display> Serialize for Through<'_, T> {
	fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
		serializer.collect_str(self.0)
	}
}

/// A tag name as the library's `Display` writes it: a `!`, then the name.
struct TagName(&'static str);

impl Display for TagName {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(f, "!{}", self.0)
	}
}

/// Trees of text, sequences, mappings of any key, and tagged values.
enum Tree {
	Text(String),
	Seq(Vec<Tree>),
	Map(Vec<(Tree, Tree)>),
	Tagged(&'static str, Box<Tree>),
}

impl Serialize for Tree {
	fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
		match self {
			Tree::Text(text) => serializer.serialize_str(text),
			Tree::Seq(items) => Sequence(items.as_slice()).serialize(serializer),
			Tree::Map(entries) => Entries(entries.as_slice()).serialize(serializer),
			Tree::Tagged(name, inner) => {
				let mut map = serializer.serialize_map(Some(1))?;
				map.serialize_entry(&Through(&TagName(name)), inner)?;
				map.end()
			}
		}
	}
}

const TAG_NAMES: &[&str] = &["x", "reset", "!", "a b", "!x", "!!x"];

const PIECES: &[&str] = &[
	"a", " ", "\n", ": ", "- ", "#", "'", "\"", "\t", "\r", "é", "\u{85}", "\u{2028}", "\u{1}",
	"true", "12", "0x1A", "---", "...",
];

/// Strings of zero to six pieces. The last piece is a run of seventy `x`.
pub(super) fn hostile_string(rng: &mut Rng) -> String {
	let mut text = String::new();
	for _ in 0..rng.below(7) {
		match PIECES.get(rng.below(PIECES.len() + 1)) {
			Some(piece) => text.push_str(piece),
			None => text.push_str(&"x".repeat(70)),
		}
	}
	text
}

fn hostile_tree(rng: &mut Rng, depth: usize) -> Tree {
	if depth == 0 || rng.below(3) == 0 {
		return Tree::Text(hostile_string(rng));
	}
	let below = depth.saturating_sub(1);
	let children = rng.below(4);
	match rng.below(3) {
		0 => Tree::Seq((0..children).map(|_| hostile_tree(rng, below)).collect()),
		1 => Tree::Map(
			(0..children)
				.map(|_| (hostile_tree(rng, below), hostile_tree(rng, below)))
				.collect(),
		),
		_ => {
			let name = TAG_NAMES.get(rng.below(TAG_NAMES.len())).copied();
			Tree::Tagged(name.unwrap_or("x"), Box::new(hostile_tree(rng, below)))
		}
	}
}

#[test]
fn the_corpus_is_written_as_the_old_library_writes_it() {
	let mut texts = files();
	texts.extend(PINNED.iter().map(|text| text.to_string()));
	texts.extend(structured(0x5eed_0101, 4_000));
	texts.extend(random_documents(0x5eed_0102, 3_000));
	let mut compared = 0_usize;
	for text in &texts {
		if let Ok(document) = yaml_serde::from_str::<Value>(text) {
			same(&document);
			compared = compared.saturating_add(1);
		}
	}
	assert!(compared > 1_000, "only {compared} documents were compared");
}

#[test]
fn generated_trees_are_written_as_the_old_library_writes_them() {
	let mut rng = Rng::new(0x5eed_0103);
	for _ in 0..20_000 {
		same(&value(&mut rng, 4));
	}
}

#[test]
fn trees_with_hostile_strings_are_written_as_the_old_library_writes_them() {
	let mut rng = Rng::new(0x5eed_0104);
	for _ in 0..5_000 {
		same(&hostile_tree(&mut rng, 4));
	}
}

#[test]
fn a_one_entry_mapping_under_a_key_fails_as_before() {
	let inner = Entries(&[("a", 1)]);
	let nested = [(inner, 2)];
	let mapping_key = Entries(&nested);
	same(&mapping_key);
	assert_eq!(message(old(&mapping_key)), Some(UNDER_A_KEY.to_owned()));

	let tagged_value = Value::Tagged(Box::new(TaggedValue {
		tag: Tag::new("y"),
		value: Value::String("x".to_owned()),
	}));
	let tagged = [(tagged_value, 1)];
	let tagged_key = Entries(&tagged);
	same(&tagged_key);
	assert_eq!(message(old(&tagged_key)), Some(UNDER_A_KEY.to_owned()));
}

/// A `Display` that writes a bang and then several pieces, as it would write
/// the text `!a-b`. The fields are runtime values, so that the formatter hands
/// each one over as its own piece; literal arguments would be joined into one.
/// Outside a tag position the bang is text.
struct BangThenPieces(&'static str, &'static str);

impl Display for BangThenPieces {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(f, "!{}-{}", self.0, self.1)
	}
}

#[test]
fn a_bang_then_several_pieces_is_text_outside_a_tag() {
	let bang = BangThenPieces("a", "b");
	same(&Through(&bang));
	same(&Sequence(&[Through(&bang)]));
	same(&Entries(&[("k", Through(&bang)), ("j", Through(&bang))]));
	same(&Entries(&[(Through(&bang), 1), (Through(&bang), 2)]));
	// In the key of a one-entry map the same text is read as a tag, whose bang
	// is dropped on both sides.
	same(&Entries(&[(Through(&bang), 1)]));
}

/// A `Display` that writes one piece and then fails, as a full writer does.
struct FailingDisplay;

impl Display for FailingDisplay {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str("!a")?;
		Err(fmt::Error)
	}
}

/// A `Display` that fails while it writes is an error of `to_string`, with no
/// place, both as a value and as a key. The library in use panics there, so
/// only this side is run.
#[test]
fn a_display_that_fails_while_writing_is_an_error_not_a_panic() {
	const FAILED: &str = "a Display implementation returned an error unexpectedly";
	let value = crate::ser_events::to_string(&Through(&FailingDisplay)).expect_err("an error");
	assert_eq!(value.to_string(), FAILED);
	assert!(value.location().is_none());
	let key = Entries(&[(Through(&FailingDisplay), 1)]);
	let key = crate::ser_events::to_string(&key).expect_err("an error");
	assert_eq!(key.to_string(), FAILED);
	assert!(key.location().is_none());
}

/// One enum, written as a derive writes it: externally tagged variants.
enum Shape {
	Unit,
	Newtype(String),
	Tuple(String, u8),
	Struct { name: String },
}

impl Serialize for Shape {
	fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
		match self {
			Shape::Unit => serializer.serialize_unit_variant("Shape", 0, "Unit"),
			Shape::Newtype(text) => {
				serializer.serialize_newtype_variant("Shape", 1, "Newtype", text)
			}
			Shape::Tuple(text, number) => {
				let mut tuple = serializer.serialize_tuple_variant("Shape", 2, "Tuple", 2)?;
				tuple.serialize_field(text)?;
				tuple.serialize_field(number)?;
				tuple.end()
			}
			Shape::Struct { name } => {
				let mut fields = serializer.serialize_struct_variant("Shape", 3, "Struct", 1)?;
				fields.serialize_field("name", name)?;
				fields.end()
			}
		}
	}
}

fn shapes() -> Vec<Shape> {
	vec![
		Shape::Unit,
		Shape::Newtype("x".to_owned()),
		Shape::Tuple("y".to_owned(), 3),
		Shape::Struct {
			name: "z".to_owned(),
		},
	]
}

#[test]
fn enum_variants_are_tagged_as_before() {
	for shape in shapes() {
		same(&shape);
	}
	same(&Sequence(&shapes()));
	for shape in shapes() {
		let entries = [("k", shape)];
		same(&Entries(&entries));
	}
	for shape in shapes() {
		let entries = [(shape, 1)];
		same(&Entries(&entries));
	}
}

/// An enum that holds a value in a variant, to show what the variant holds.
enum Holder<T> {
	Newtype(T),
	Tuple(T),
	Struct(T),
}

impl<T: Serialize> Serialize for Holder<T> {
	fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
		match self {
			Holder::Newtype(inner) => {
				serializer.serialize_newtype_variant("Holder", 0, "Newtype", inner)
			}
			Holder::Tuple(inner) => {
				let mut tuple = serializer.serialize_tuple_variant("Holder", 1, "Tuple", 1)?;
				tuple.serialize_field(inner)?;
				tuple.end()
			}
			Holder::Struct(inner) => {
				let mut fields = serializer.serialize_struct_variant("Holder", 2, "Struct", 1)?;
				fields.serialize_field("value", inner)?;
				fields.end()
			}
		}
	}
}

#[test]
fn nested_enums_fail_as_before() {
	let newtype = Holder::Newtype(Shape::Newtype("x".to_owned()));
	let tuple = Holder::Tuple(Shape::Tuple("x".to_owned(), 1));
	let fields = Holder::Struct(Shape::Struct {
		name: "x".to_owned(),
	});
	// A tuple or struct variant holding its own kind takes the outer variant's
	// tag at its start, so the inner one finds no tag and is written. Only a
	// newtype holding a newtype finds a tag already taken, and fails.
	for (text, outcome, expected) in [
		(
			"newtype",
			message(new(&newtype)),
			Some(NESTED_ENUM.to_owned()),
		),
		("tuple", message(new(&tuple)), None),
		("struct", message(new(&fields)), None),
	] {
		assert_eq!(outcome, expected, "{text}");
	}
	same(&newtype);
	same(&tuple);
	same(&fields);

	let one_entry: BTreeMap<&str, i32> = BTreeMap::from([("k", 1)]);
	same(&Holder::Newtype(one_entry));

	let tag = Tag::new("y");
	let keyed = [(Through(&tag), 1)];
	let tagged_mapping = Holder::Newtype(Entries(&keyed));
	same(&tagged_mapping);
	assert_eq!(message(new(&tagged_mapping)), Some(NESTED_ENUM.to_owned()));
}

struct Point {
	x: i32,
	y: String,
}

impl Serialize for Point {
	fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
		let mut point = serializer.serialize_struct("Point", 2)?;
		point.serialize_field("x", &self.x)?;
		point.serialize_field("y", &self.y)?;
		point.end()
	}
}

struct Unit;

impl Serialize for Unit {
	fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
		serializer.serialize_unit_struct("Unit")
	}
}

#[test]
fn scalar_kinds_are_written_as_before() {
	same(&Point {
		x: 1,
		y: "b".to_owned(),
	});
	same(&(1, "a", true));
	same(&Unit);
	same(&None::<i32>);
	same(&Some("x"));
	same(&'a');
	same(&'\n');
	same(&i128::MIN);
	same(&u128::MAX);
	same(&0.1_f32);
	same(&1e14_f32);
	same(&f32::NAN);
	same(&1e16_f64);
	same(&-0.0_f64);
	same(&f64::NAN);
	same(&f64::NEG_INFINITY);

	same(&BTreeMap::<&str, i32>::new());
	same(&BTreeMap::from([("a", 1)]));
	same(&BTreeMap::from([("a", 1), ("b", 2)]));

	for key in ["!", "", "a"] {
		let entries = [(Through(key), 1)];
		same(&Entries(&entries));
	}
}

struct Bytes;

impl Serialize for Bytes {
	fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
		serializer.serialize_bytes(b"ab")
	}
}

/// A value that the serializer refuses, as a `Serialize` may do.
enum Item {
	Text(&'static str),
	Refuse,
}

impl Serialize for Item {
	fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
		match self {
			Item::Text(text) => serializer.serialize_str(text),
			Item::Refuse => Err(<S::Error as serde::ser::Error>::custom("no")),
		}
	}
}

#[test]
fn errors_of_the_value_are_passed_on() {
	same(&Bytes);
	same(&Sequence(&[Item::Text("a"), Item::Refuse]));
	same(&Sequence(&[Item::Refuse]));
}

/// A map that is opened, given a key, and ended without a value.
struct HalfMap;

impl Serialize for HalfMap {
	fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
		let mut map = serializer.serialize_map(None)?;
		map.serialize_key("k")?;
		map.end()
	}
}

#[test]
fn half_built_values_behave_as_before() {
	same(&HalfMap);
}

#[test]
fn a_tag_is_cut_at_its_first_nul() {
	let tagged = Value::Tagged(Box::new(TaggedValue {
		tag: Tag::new("a\0b"),
		value: Value::String("x".to_owned()),
	}));
	same(&tagged);
}

#[test]
fn to_string_builds_no_value() {
	let sources = [
		("ser_events.rs", include_str!("../ser_events.rs")),
		("emit/analyze.rs", include_str!("../emit/analyze.rs")),
		("emit/mod.rs", include_str!("../emit/mod.rs")),
		("emit/scalar.rs", include_str!("../emit/scalar.rs")),
		("emit/style.rs", include_str!("../emit/style.rs")),
		("emit/writer.rs", include_str!("../emit/writer.rs")),
	];
	for (name, source) in sources {
		assert!(
			!source.contains("crate::value") && !source.contains("to_value"),
			"{name} builds a value"
		);
	}
}

/// Over the corpus: a text read to a value of ours, written by our `to_string`
/// and read back, gives the same value; and the bytes written are those the
/// library in use writes for the same value. A text the two readings do not
/// agree on (the differences of section 8) is not compared.
#[test]
fn a_value_of_the_corpus_is_written_and_read_back_as_the_old_library_does() {
	let mut texts = files();
	texts.extend(PINNED.iter().map(|text| text.to_string()));
	texts.extend(structured(0x5eed_0201, 2_000));
	texts.extend(random_documents(0x5eed_0202, 1_500));
	let mut compared = 0_usize;
	for text in &texts {
		let Ok(ours) = crate::de::value_from_str(text, Limits::default()) else {
			continue;
		};
		let Ok(old) = yaml_serde::from_str::<yaml_serde::Value>(text) else {
			continue;
		};
		if from_old(&old) != ours {
			continue;
		}
		let written = crate::ser_events::to_string(&ours).map_err(|error| error.to_string());
		let old_written = yaml_serde::to_string(&old).map_err(|error| error.to_string());
		assert_eq!(written, old_written, "input {text:.60?}");
		if let Ok(written) = written {
			let back = crate::de::value_from_str(&written, Limits::default())
				.map_err(|error| error.to_string());
			assert_eq!(back, Ok(ours.clone()), "input {text:.60?}");
		}
		compared = compared.saturating_add(1);
	}
	assert!(compared > 1_000, "only {compared} values were compared");
}
