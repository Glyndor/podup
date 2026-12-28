use std::collections::BTreeMap;
use std::fmt::Debug;

use serde::de::DeserializeOwned;
use serde::Deserialize;

use super::from_value;
use crate::differential::value_mirror::{from_old, old};
use crate::number::Number;
use crate::value::{Mapping, TaggedValue, Value};

type Old = yaml_serde::Value;

/// The inputs that the reading and the serializing tests share.
const SHAPES: [&str; 13] = [
	"true",
	"5",
	"-1",
	"1.5",
	"x",
	"~",
	"[1, [2, x]]",
	"{a: {b: 1}}",
	"!a 1",
	"!a [1]",
	"!a {k: !b 2}",
	"a: &x 1\nb: *x\n",
	"\"\"",
];

/// Our value of `text`, as the old library reads it and we convert it.
fn shaped(text: &str) -> Value {
	from_old(&old(text))
}

/// The place of an error, when the error has one.
fn place(error: &yaml_serde::Error) -> Option<(usize, usize)> {
	error.location().map(|at| (at.line(), at.column()))
}

/// The text of a reading: the value's text through `show`, or the error's
/// place and message.
fn reading<T>(result: Result<T, yaml_serde::Error>, show: impl FnOnce(T) -> String) -> String {
	match result {
		Ok(value) => format!("ok {}", show(value)),
		Err(error) => format!("err {:?} {error}", place(&error)),
	}
}

/// Our `from_value` and the old one read `text` as `T` with the same result:
/// the same value text, or the same error text.
fn agrees<T: DeserializeOwned + Debug>(text: &str) {
	let ours = from_value::<T>(shaped(text))
		.map(|value| format!("{value:?}"))
		.map_err(|error| error.to_string());
	let theirs = yaml_serde::from_value::<T>(old(text))
		.map(|value| format!("{value:?}"))
		.map_err(|error| error.to_string());
	assert_eq!(ours, theirs, "{text:?} as {}", std::any::type_name::<T>());
}

#[test]
fn the_old_reader_builds_our_value() {
	for text in SHAPES {
		let ours = Value::deserialize(yaml_serde::Deserializer::from_str(text)).expect(text);
		assert_eq!(
			format!("{ours:?}"),
			format!("{:?}", shaped(text)),
			"{text:?}"
		);
	}
}

#[test]
fn a_duplicate_key_is_refused_with_the_old_text() {
	for text in [
		"a: 1\na: 2\n",
		"1: a\n0x1: b\n",
		"~: 1\nnull: 2\n",
		"true: 1\nTrue: 2\n",
		"[1]: a\n[1]: b\n",
	] {
		let theirs = yaml_serde::from_str::<Old>(text).expect_err(text);
		let ours = Value::deserialize(yaml_serde::Deserializer::from_str(text)).expect_err(text);
		assert_eq!(
			(ours.to_string(), place(&ours)),
			(theirs.to_string(), place(&theirs)),
			"{text:?}"
		);
	}
}

#[test]
fn a_wide_integer_is_refused() {
	let text = "a: 18446744073709551616\n";
	let theirs = yaml_serde::from_str::<Old>(text).expect_err(text);
	let ours = Value::deserialize(yaml_serde::Deserializer::from_str(text)).expect_err(text);
	assert_eq!(
		(ours.to_string(), place(&ours)),
		(theirs.to_string(), place(&theirs))
	);
}

#[test]
fn mapping_number_and_tagged_match() {
	for text in ["{a: 1}", "~", "[1]", "5", "x", "!t 1"] {
		let ours = reading(
			Mapping::deserialize(yaml_serde::Deserializer::from_str(text)),
			|map| format!("{:?}", Value::Mapping(map)),
		);
		let theirs = reading(yaml_serde::from_str::<yaml_serde::Mapping>(text), |map| {
			format!("{:?}", from_old(&Old::Mapping(map)))
		});
		assert_eq!(ours, theirs, "Mapping of {text:?}");

		let ours = reading(
			Number::deserialize(yaml_serde::Deserializer::from_str(text)),
			|number| format!("{:?}", Value::Number(number)),
		);
		let theirs = reading(yaml_serde::from_str::<yaml_serde::Number>(text), |number| {
			format!("{:?}", from_old(&Old::Number(number)))
		});
		assert_eq!(ours, theirs, "Number of {text:?}");

		let ours = reading(
			TaggedValue::deserialize(yaml_serde::Deserializer::from_str(text)),
			|tagged| format!("{:?}", Value::Tagged(Box::new(tagged))),
		);
		let theirs = reading(
			yaml_serde::from_str::<yaml_serde::value::TaggedValue>(text),
			|tagged| format!("{:?}", from_old(&Old::Tagged(Box::new(tagged)))),
		);
		assert_eq!(ours, theirs, "TaggedValue of {text:?}");
	}
}

#[test]
fn our_value_serializes_as_the_old_one() {
	for text in SHAPES {
		let ours = shaped(text);
		assert_eq!(
			yaml_serde::to_value(&ours).expect(text),
			old(text),
			"{text:?}"
		);
		assert_eq!(
			yaml_serde::to_string(&ours).expect(text),
			yaml_serde::to_string(&old(text)).expect(text),
			"{text:?}"
		);
	}
}

#[test]
fn to_value_of_a_value_is_itself() {
	for text in SHAPES {
		let ours = shaped(text);
		let copy = crate::ser::to_value(ours.clone()).expect(text);
		assert_eq!(format!("{copy:?}"), format!("{ours:?}"), "{text:?}");
	}
}

#[test]
fn from_value_of_every_shape_matches() {
	for text in [
		"true",
		"5",
		"-1",
		"300",
		"1.5",
		"x",
		"\"5\"",
		"~",
		"[]",
		"[1, 2]",
		"[1, 2, 3]",
		"{}",
		"{a: 1}",
		"!t 5",
		"!t ~",
	] {
		agrees::<bool>(text);
		agrees::<u8>(text);
		agrees::<i64>(text);
		agrees::<u64>(text);
		agrees::<i128>(text);
		agrees::<f64>(text);
		agrees::<char>(text);
		agrees::<String>(text);
		agrees::<()>(text);
		agrees::<Option<u8>>(text);
		agrees::<Vec<u8>>(text);
		agrees::<(u8, u8)>(text);
		agrees::<BTreeMap<String, u8>>(text);
	}
}

// The fields are read by the derived `Deserialize`; reading them through
// `Debug` does not count for the lint, so the lint is silenced here.
#[allow(dead_code)]
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
	a: Option<u8>,
	b: Vec<u8>,
}

#[allow(dead_code)]
#[derive(Debug, Deserialize)]
enum Shape {
	Unit,
	New(u8),
	Tup(u8, u8),
	St { a: u8 },
}

#[allow(dead_code)]
#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum Either {
	Num(u8),
	Text(String),
}

#[test]
fn from_value_of_derived_types_matches() {
	for text in [
		"{a: 1}",
		"{z: 1}",
		"~",
		"Unit",
		"!Unit ~",
		"!New 1",
		"!Tup [1,2]",
		"!Tup []",
		"!St {a: 1}",
		"!St 1",
		"!Nope 1",
		"New",
		"7",
	] {
		agrees::<Record>(text);
		agrees::<Shape>(text);
		agrees::<Either>(text);
	}
}

/// An enum with an empty tuple variant.
#[allow(dead_code)]
#[derive(Debug, Deserialize)]
enum EmptyTuple {
	Empty(),
}

/// A tagged empty sequence read as the empty tuple variant: the same error as
/// the library in use gives.
#[test]
fn an_empty_tuple_variant_from_a_value_matches_the_old_library() {
	let ours = from_value::<EmptyTuple>(Value::Tagged(Box::new(TaggedValue {
		tag: crate::value::Tag::new("Empty"),
		value: Value::Sequence(Vec::new()),
	})))
	.map(|value| format!("{value:?}"))
	.map_err(|error| error.to_string());
	let theirs = yaml_serde::from_value::<EmptyTuple>(yaml_serde::Value::Tagged(Box::new(
		yaml_serde::value::TaggedValue {
			tag: yaml_serde::value::Tag::new("Empty"),
			value: yaml_serde::Value::Sequence(Vec::new()),
		},
	)))
	.map(|value| format!("{value:?}"))
	.map_err(|error| error.to_string());
	assert_eq!(ours, theirs);
	assert!(
		ours.as_ref()
			.is_err_and(|text| text.contains("unit value, expected tuple variant")),
		"{ours:?}"
	);
}

/// Integers past 64 bits, read as a value through the nodes: refused as the
/// tree refuses them, and as the library in use does.
#[test]
fn wide_integers_are_refused_as_a_value_on_the_node_path() {
	for text in [
		"340282366920938463463374607431768211455",
		"-170141183460469231731687303715884105728",
	] {
		let nodes = crate::de::node_from_str::<Value>(text, crate::limits::Limits::default())
			.map_err(|error| error.to_string());
		let tree = crate::de::value_from_str(text, crate::limits::Limits::default())
			.map_err(|error| error.to_string());
		assert!(
			yaml_serde::from_str::<yaml_serde::Value>(text).is_err(),
			"{text}"
		);
		assert!(nodes.is_err(), "{text}: {nodes:?}");
		assert_eq!(nodes, tree, "{text}");
	}
}

/// A visitor that reads the first item of a sequence and leaves the rest.
struct FirstOnly(u8);

impl<'de> Deserialize<'de> for FirstOnly {
	fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
		deserializer.deserialize_seq(FirstOnlyVisitor)
	}
}

struct FirstOnlyVisitor;

impl<'de> serde::de::Visitor<'de> for FirstOnlyVisitor {
	type Value = FirstOnly;

	fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		formatter.write_str("a sequence")
	}

	fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<FirstOnly, A::Error> {
		Ok(FirstOnly(seq.next_element()?.unwrap_or(0)))
	}
}

#[test]
fn a_sequence_with_items_left_unread_is_refused_as_before() {
	let text = "[1, 2]";
	let ours = from_value::<FirstOnly>(shaped(text))
		.map(|first| first.0)
		.map_err(|error| error.to_string());
	let theirs = yaml_serde::from_value::<FirstOnly>(old(text))
		.map(|first| first.0)
		.map_err(|error| error.to_string());
	assert_eq!(ours, theirs);
	assert_eq!(
		ours,
		Err("invalid length 2, expected fewer elements in sequence".to_owned())
	);
}

/// A borrowed value reads as the owned one does and as the old library's
/// borrowed value does, and the caller still has the value afterwards.
#[test]
fn a_borrowed_value_reads_as_the_owned_one_and_stays_whole() {
	#[derive(Deserialize, Debug, PartialEq)]
	struct Pair {
		a: BTreeMap<String, u8>,
		b: Option<Vec<i64>>,
	}
	let text = "{a: {x: 1, y: 2}, b: [3, 4]}";
	let value = shaped(text);
	let borrowed = Pair::deserialize(&value).map_err(|error| error.to_string());
	let owned = from_value::<Pair>(value.clone()).map_err(|error| error.to_string());
	let theirs = Pair::deserialize(&old(text)).map_err(|error| error.to_string());
	assert_eq!(borrowed, owned);
	assert_eq!(
		borrowed.as_ref().map(|pair| pair.b.clone()),
		theirs.as_ref().map(|pair| pair.b.clone())
	);
	assert_eq!(value, shaped(text));
	assert!(borrowed.is_ok());
}

#[derive(Debug, Deserialize)]
struct PortsDoc {
	#[allow(dead_code)]
	services: BTreeMap<String, PortsService>,
}

#[derive(Debug, Deserialize)]
struct PortsService {
	#[allow(dead_code)]
	ports: Vec<u16>,
}

#[test]
fn a_bad_element_of_a_list_is_named_by_its_index_and_key_path() {
	let error = from_value::<PortsDoc>(shaped("services:\n  web:\n    ports: [80, \"x\"]\n"))
		.expect_err("\"x\" is not a port");
	assert_eq!(error.path().as_deref(), Some("services.web.ports[1]"));
}

#[derive(Debug, Deserialize)]
struct CaseService {
	image: String,
}

#[derive(Debug, Deserialize)]
struct CaseDoc {
	services: BTreeMap<String, CaseService>,
}

#[derive(Debug, Deserialize)]
struct CaseInner {
	#[allow(dead_code)]
	ports: Vec<u8>,
}

#[derive(Debug, Deserialize)]
struct CaseOuter {
	#[serde(rename = "1")]
	#[allow(dead_code)]
	one: CaseInner,
}

#[test]
fn a_plain_numeric_key_is_read_as_its_text() {
	let doc = crate::from_str::<CaseDoc>("services:\n  1:\n    image: nginx\n")
		.expect("a plain scalar is text");
	assert_eq!(doc.services["1"].image, "nginx");
}

#[test]
fn a_failing_value_under_a_numeric_key_is_named_by_its_key_path_on_its_line() {
	let error =
		crate::from_str::<CaseOuter>("{\"1\": {\"ports\": 5}}").expect_err("5 is not a list");
	assert_eq!(error.path().as_deref(), Some("1.ports"));
	assert_eq!(error.location().map(|at| at.line()), Some(1));
}
