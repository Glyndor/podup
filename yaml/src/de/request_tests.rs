//! The typed requests of a node, each compared with what `yaml_serde` gives for
//! the same request and the same text.

use std::collections::BTreeMap;
use std::fmt::Debug;

use serde::de::DeserializeOwned;
use serde::Deserialize;

use crate::de::node_from_str;
use crate::error::Error;
use crate::limits::Limits;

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

/// Each input reads the same way as `T` with the nodes and with `yaml_serde`.
fn same<T: Debug + DeserializeOwned>(inputs: &[&str]) {
	for input in inputs {
		let ours = render(node_from_str::<T>(input, Limits::default()));
		let theirs = old_render(yaml_serde::from_str::<T>(input));
		assert_eq!(ours, theirs, "input {input:?}");
	}
}

/// The text of the error the nodes give for `input` as `T`.
fn our_error<T: Debug + DeserializeOwned>(input: &str) -> String {
	node_from_str::<T>(input, Limits::default())
		.expect_err("the nodes refuse this input")
		.to_string()
}

/// The text of the error `yaml_serde` gives for `input` as `T`.
fn old_error<T: Debug + DeserializeOwned>(input: &str) -> String {
	yaml_serde::from_str::<T>(input)
		.expect_err("yaml_serde refuses this input")
		.to_string()
}

#[test]
fn bools_match() {
	same::<bool>(&[
		"true",
		"True",
		"yes",
		"\"true\"",
		"!!bool true",
		"!!str true",
		"!!bool |-\n true",
		"|-\n true",
		"5",
		"[]",
	]);
}

const INTEGERS: &[&str] = &[
	"0",
	"-0",
	"5",
	"+5",
	"-1",
	"300",
	"0755",
	"0x1A",
	"0o7",
	"\"5\"",
	"!!int 5",
	"!!int x",
	"18446744073709551615",
	"18446744073709551616",
	"-9223372036854775809",
	"340282366920938463463374607431768211456",
	"1.5",
	"~",
];

#[test]
fn integers_match() {
	same::<u8>(INTEGERS);
	same::<i8>(INTEGERS);
	same::<i32>(INTEGERS);
	same::<u64>(INTEGERS);
	same::<i64>(INTEGERS);
	same::<u128>(INTEGERS);
	same::<i128>(INTEGERS);
}

#[test]
fn floats_match() {
	let inputs = [
		"1.5", "1e3", "5", "0755", ".inf", "-.Inf", ".nan", "+.nan", "inf", "\"1.5\"",
	];
	same::<f64>(&inputs);
	same::<f32>(&inputs);
}

#[test]
fn strings_take_the_written_text() {
	let inputs = ["x", "\"x\"", "5", "true", "~", "\"\"", "!t x", "[]", "{}"];
	same::<String>(&inputs);
	same::<char>(&inputs);
}

/// A struct with an optional field. The field is read only by the derived
/// `Deserialize`, which the dead-code lint does not count.
#[derive(Deserialize, Debug)]
#[allow(dead_code)]
struct OptionalField {
	a: Option<String>,
}

#[test]
fn options_and_units_match() {
	let inputs = [
		"~",
		"null",
		"\"\"",
		"\"~\"",
		"!!null ~",
		"!!null x",
		"!!str ~",
		"!t ~",
		"5",
		"[]",
		"",
		"a: !!null x",
	];
	same::<Option<String>>(&inputs);
	same::<()>(&inputs);
	same::<OptionalField>(&inputs);
}

/// A struct with one field. The field is read only by the derived
/// `Deserialize`, which the dead-code lint does not count.
#[derive(Deserialize, Debug)]
#[allow(dead_code)]
struct Ab {
	a: u8,
}

#[test]
fn sequences_and_maps_match() {
	let inputs = [
		"[1,2]", "[1]", "[1,2,3]", "~", "", "\"\"", "{}", "a: 1", "!t [1,2]",
	];
	same::<Vec<u8>>(&inputs);
	same::<(u8, u8)>(&inputs);
	same::<BTreeMap<String, u8>>(&inputs);
	same::<Ab>(&inputs);
}

/// An enum with all four kinds of variant. Its fields are read only by the
/// derived `Deserialize`, which the dead-code lint does not count.
#[derive(Deserialize, Debug)]
#[allow(dead_code)]
enum Kind {
	Unit,
	New(u8),
	Tup(u8, u8),
	St { a: u8 },
}

/// A struct with one enum field, read from a document that may hold an alias.
#[derive(Deserialize, Debug)]
#[allow(dead_code)]
struct KindField {
	a: Kind,
}

/// A struct with two enum fields, so that an alias can name a tagged node.
#[derive(Deserialize, Debug)]
#[allow(dead_code)]
struct Pair {
	a: Kind,
	b: Kind,
}

#[derive(Deserialize, Debug)]
#[allow(dead_code)]
enum Inner {
	A,
	B,
}

/// An enum whose variant holds another enum.
#[derive(Deserialize, Debug)]
#[allow(dead_code)]
enum Outer {
	New(Inner),
}

const KINDS: &[&str] = &[
	"Unit",
	"!Unit",
	"!New 5",
	"!Tup [1,2]",
	"!St {a: 1}",
	"!St 1",
	"!Nope 1",
	"{a: 1}",
	"[1]",
	"~",
	"a: &x !New 1\nb: *x",
	"!New !New 1",
	"[!New x]",
];

#[test]
fn enums_match() {
	same::<Kind>(KINDS);
	same::<Vec<Kind>>(KINDS);
	same::<KindField>(KINDS);
	same::<Pair>(KINDS);
	same::<Outer>(KINDS);
	same::<Outer>(&["!New A", "!New !A", "!New x", "!New {a: 1}"]);
}

/// A newtype struct.
#[derive(Deserialize, Debug)]
#[allow(dead_code)]
struct Newtype(u8);

/// An untagged enum, which the derive reads through the untyped path.
#[derive(Deserialize, Debug)]
#[allow(dead_code)]
#[serde(untagged)]
enum Untagged {
	Num(u8),
	Words(String),
}

/// A struct that collects the keys it does not name.
#[derive(Deserialize, Debug)]
#[allow(dead_code)]
struct Flat {
	a: u8,
	#[serde(flatten)]
	rest: BTreeMap<String, u8>,
}

/// A struct that refuses a key it does not name.
#[derive(Deserialize, Debug)]
#[allow(dead_code)]
#[serde(deny_unknown_fields)]
struct Strict {
	a: u8,
}

/// A struct with a field that the input may leave out.
#[derive(Deserialize, Debug)]
#[allow(dead_code)]
struct Need {
	a: u8,
	b: u8,
}

#[test]
fn derived_shapes_match() {
	let inputs = ["5", "[1]", "a: 1", "a: 1\nb: 2"];
	same::<Newtype>(&inputs);
	same::<Untagged>(&inputs);
	same::<Flat>(&inputs);
	same::<Strict>(&inputs);
	same::<Need>(&inputs);
}

#[test]
fn new_integer_spellings_are_text_to_a_typed_field() {
	let old_u64 = old_error::<u64>("zz");
	for spelling in ["0b101", "+0x1A"] {
		let ours = our_error::<u64>(spelling);
		assert!(ours.contains("invalid type: string"), "{ours}");
		assert_eq!(ours, old_u64.replace("zz", spelling));
	}
	let ours = our_error::<i64>("-0x10");
	assert!(ours.contains("invalid type: string"), "{ours}");
	assert_eq!(ours, old_error::<i64>("zz").replace("zz", "-0x10"));
}

#[test]
fn borrowed_strings_are_not_offered() {
	assert_eq!(yaml_serde::from_str::<&str>("abc").ok(), Some("abc"));
	let error = node_from_str::<&str>("abc", Limits::default())
		.expect_err("a borrowed string is not offered");
	let text = error.to_string();
	assert!(text.contains("expected a borrowed string"), "{text}");
}

/// A string read from a core tag keeps the text, as the library does.
#[test]
fn a_core_tag_on_a_string_keeps_its_text_as_before() {
	same::<String>(&["!!int x", "!!null ~"]);
}

/// A collection as a key: the error names the value with `?`, as the library does.
#[test]
fn a_collection_key_is_named_by_the_question_mark_as_before() {
	same::<BTreeMap<Vec<u8>, u8>>(&["? [1]\n: x"]);
	same::<BTreeMap<String, u8>>(&["? {a: 1}\n: x", "? [1]\n: x"]);
}

/// A third item of a two-item tuple variant, read through the node path.
#[test]
fn a_third_item_of_a_tuple_variant_is_refused_as_before() {
	same::<Kind>(&["!Tup [1,2,3]"]);
}

/// A variant whose first item is skipped, and whose next item carries a tag.
#[derive(Deserialize, Debug)]
#[allow(dead_code)]
enum Skipped {
	Two(serde::de::IgnoredAny, Option<u8>),
	Three(serde::de::IgnoredAny, u8),
	St {
		a: serde::de::IgnoredAny,
		b: Option<u8>,
	},
}

/// A field that is an enum whose variant skips its node, and a tagged next field.
#[derive(Deserialize, Debug)]
#[allow(dead_code)]
enum Skipper {
	New(serde::de::IgnoredAny),
	Unit,
}

#[derive(Deserialize, Debug)]
#[allow(dead_code)]
struct SkipField {
	a: Skipper,
	b: Option<u8>,
}

#[test]
fn a_skipped_node_leaves_the_next_read_as_before() {
	same::<Skipped>(&[
		"!Two [1, !!null 2]",
		"!Two [1, !!null ~]",
		"!Two [1, 2]",
		"!Three [1, !!bool true]",
		"!St {a: 1, b: !!null 2}",
		"!St {a: 1, b: !!null ~}",
	]);
	same::<SkipField>(&[
		"a: !New [1]\nb: !!null 2",
		"a: !New [1]\nb: !!null ~",
		"a: !New {x: 1}\nb: !!str 2",
	]);
}

/// A newtype struct nested in itself, read past and under the depth ceiling.
#[derive(Deserialize, Debug)]
#[allow(dead_code)]
struct Nest(Vec<Nest>);

#[test]
fn a_newtype_nested_past_the_ceiling_is_refused_as_before() {
	let shallow = format!("{}{}", "[".repeat(50), "]".repeat(50));
	let deep = format!("{}{}", "[".repeat(100), "]".repeat(100));
	same::<Nest>(&[shallow.as_str(), deep.as_str()]);
	assert!(
		our_error::<Nest>(&deep).contains("recursion limit exceeded"),
		"{deep:.20}"
	);
}

#[test]
fn an_empty_value_under_a_tag_in_a_nested_enum_is_refused_as_before() {
	same::<Outer>(&["!New ''", "!New \"\""]);
	assert!(
		our_error::<Outer>("!New ''").contains("deserializing nested enum in Outer::New"),
		"nested enum message"
	);
}

/// A sequence and a map field, read from an empty plain scalar.
#[derive(Deserialize, Debug)]
#[allow(dead_code)]
struct AbsentSeq {
	k: Vec<u8>,
}

#[derive(Deserialize, Debug)]
#[allow(dead_code)]
struct AbsentMap {
	k: BTreeMap<String, u8>,
}

/// An empty plain scalar, with or without a core tag, reads as an empty
/// sequence or map, and an empty quoted one is refused: as the library does.
#[test]
fn an_empty_tagged_plain_scalar_reads_as_an_empty_sequence_or_map_as_before() {
	let inputs = [
		"k: !!str\n",
		"k: !!int\n",
		"k: !!null\n",
		"k:\n",
		"k: ''\n",
		"k: !!str ''\n",
	];
	same::<AbsentSeq>(&inputs);
	same::<AbsentMap>(&inputs);
	same::<Vec<u8>>(&["!!str"]);
	same::<BTreeMap<String, u8>>(&["!!str"]);
}

/// Two `u8` fields, the second of which is an alias of the first.
#[derive(Deserialize, Debug)]
#[allow(dead_code)]
struct TwoU8 {
	a: u8,
	b: u8,
}

#[test]
fn an_alias_is_read_by_a_u8_request_as_before() {
	same::<TwoU8>(&["a: &x 1\nb: *x"]);
}

#[test]
fn a_plain_scalar_naming_a_data_variant_is_refused_as_before() {
	same::<Kind>(&["New"]);
}

#[test]
fn a_literal_block_is_text_and_not_null_as_before() {
	same::<Option<String>>(&["|-\n  null"]);
	same::<()>(&["|-\n  x"]);
}

#[test]
fn an_empty_document_is_the_end_of_the_stream_for_a_typed_read_as_before() {
	same::<bool>(&[""]);
}
