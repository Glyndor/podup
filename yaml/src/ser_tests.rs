use std::collections::BTreeMap;
use std::fmt;

use serde::ser::SerializeMap as _;
use serde::Serialize;

use super::*;
use crate::differential::value_mirror::from_old;

/// Asserts that `to_value` builds the value the old library builds, or refuses
/// with the old library's message. The `Debug` text is compared, not `==`: a
/// mapping ignores the order of its entries.
fn same<T: Serialize>(value: &T) {
	let ours = to_value(value).map_err(|error| error.to_string());
	let old = yaml_serde::to_value(value)
		.map(|value| from_old(&value))
		.map_err(|error| error.to_string());
	assert_eq!(format!("{ours:?}"), format!("{old:?}"));
}

#[test]
fn scalars_match() {
	same(&true);
	same(&-1i8);
	same(&300u16);
	same(&u64::MAX);
	same(&1.5f32);
	same(&f64::NAN);
	same(&f64::INFINITY);
	same(&'x');
	same(&"s");
}

#[test]
fn wide_integers_match() {
	same(&i128::from(u64::MAX));
	same(&u128::MAX);
	same(&i128::MIN);
	same(&-5i128);
}

#[derive(Serialize)]
struct Unit;

#[derive(Serialize)]
struct Newtype(u8);

#[test]
fn units_and_options_match() {
	same(&());
	same(&None::<u8>);
	same(&Some(3));
	same(&Unit);
	same(&Newtype(7));
}

/// Writes its value through `serialize_bytes`.
struct Bytes;

impl Serialize for Bytes {
	fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
		serializer.serialize_bytes(b"ab")
	}
}

#[derive(Serialize)]
struct Pair(u8, bool);

#[test]
fn sequences_match() {
	same(&vec![1, 2]);
	same(&(1, "a"));
	same(&Pair(1, true));
	same(&Bytes);
}

#[derive(Serialize)]
enum Variants {
	Unit,
	Newtype(u8),
	Tuple(u8, String),
	Struct { field: bool },
}

#[test]
fn enum_variants_match() {
	same(&Variants::Unit);
	same(&Variants::Newtype(4));
	same(&Variants::Tuple(5, "t".to_string()));
	same(&Variants::Struct { field: true });
}

#[derive(Serialize)]
enum Empty {
	#[serde(rename = "")]
	Newtype(u8),
	#[serde(rename = "")]
	Tuple(u8, u8),
	#[serde(rename = "")]
	Struct { field: u8 },
}

#[test]
fn empty_variant_names_are_refused() {
	same(&Empty::Newtype(1));
	same(&Empty::Tuple(1, 2));
	same(&Empty::Struct { field: 1 });
	let refused = to_value(Empty::Newtype(1)).map_err(|error| error.to_string());
	assert_eq!(refused, Err("empty YAML tag is not allowed".to_string()));
}

#[derive(Serialize)]
struct Flat {
	name: u8,
	#[serde(flatten)]
	rest: BTreeMap<String, u8>,
}

#[test]
fn maps_and_structs_match() {
	let empty: BTreeMap<&str, u8> = BTreeMap::new();
	same(&empty);

	let mut two = BTreeMap::new();
	two.insert("a", 1);
	two.insert("b", 2);
	same(&two);

	let mut one = BTreeMap::new();
	one.insert("a", 1);
	same(&one);

	let mut bang = BTreeMap::new();
	bang.insert("!x", 1);
	same(&bang);

	let mut rest = BTreeMap::new();
	rest.insert("k".to_string(), 2);
	same(&Flat { name: 1, rest });
}

/// A map with the length it declares to the serializer, and its entries.
struct Map<K> {
	declared: Option<usize>,
	entries: Vec<(K, u8)>,
}

impl<K: Serialize> Serialize for Map<K> {
	fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
		let mut map = serializer.serialize_map(self.declared)?;
		for (key, value) in &self.entries {
			map.serialize_entry(key, value)?;
		}
		map.end()
	}
}

/// A key that hands its `Display` text to `collect_str`, as a tag does.
struct Collected<T>(T);

impl<T: fmt::Display> Serialize for Collected<T> {
	fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
		serializer.collect_str(&self.0)
	}
}

/// Text that `Display` writes as two pieces: a `!`, then the rest.
struct Bang(&'static str);

impl fmt::Display for Bang {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(formatter, "!{}", self.0)
	}
}

#[test]
fn keys_written_with_collect_str_match() {
	let tag = Map {
		declared: Some(1),
		entries: vec![(Collected(Tag::new("x")), 1)],
	};
	same(&tag);
	assert!(matches!(to_value(&tag), Ok(Value::Tagged(_))));

	same(&Map {
		declared: Some(1),
		entries: vec![(Collected(Tag::new("x")), 1), (Collected(Tag::new("y")), 2)],
	});
	same(&Map {
		declared: Some(1),
		entries: vec![(Collected("!x"), 1)],
	});
	same(&Map {
		declared: Some(1),
		entries: vec![(Collected("!"), 1)],
	});
	same(&Map {
		declared: Some(1),
		entries: vec![(Collected(Bang("")), 1)],
	});
}

/// Writes each key and then its value, in two calls.
struct Split {
	declared: Option<usize>,
}

impl Serialize for Split {
	fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
		let mut map = serializer.serialize_map(self.declared)?;
		map.serialize_key("a")?;
		map.serialize_value(&1u8)?;
		map.serialize_key("b")?;
		map.serialize_value(&2u8)?;
		map.end()
	}
}

#[test]
fn split_key_and_value_calls_match() {
	same(&Split { declared: Some(1) });
	same(&Split { declared: None });
}

/// Fails with the message "boom" when it is asked for its value.
struct Boom;

impl Serialize for Boom {
	fn serialize<S: serde::Serializer>(&self, _serializer: S) -> Result<S::Ok, S::Error> {
		Err(<S::Error as serde::ser::Error>::custom("boom"))
	}
}

#[test]
fn custom_errors_pass_through() {
	same(&vec![Boom]);
	let refused = to_value(vec![Boom]).map_err(|error| error.to_string());
	assert_eq!(refused, Err("boom".to_string()));
}

/// A variant that holds a map, whose keys are tags written by `collect_str`.
#[derive(Serialize)]
enum Holding {
	Holder(Map<Collected<Tag>>),
}

#[test]
fn a_variant_holding_a_map_with_a_tag_key_matches() {
	same(&Holding::Holder(Map {
		declared: Some(1),
		entries: vec![(Collected(Tag::new("y")), 1)],
	}));
	same(&Holding::Holder(Map {
		declared: Some(1),
		entries: vec![(Collected(Tag::new("x")), 1), (Collected(Tag::new("y")), 2)],
	}));
	same(&Holding::Holder(Map {
		declared: Some(1),
		entries: vec![(Collected(Tag::new("!y")), 1)],
	}));
}

#[test]
fn a_map_declared_with_one_entry_and_none_matches() {
	same(&Map::<&str> {
		declared: Some(1),
		entries: Vec::new(),
	});
}

/// Display writes three pieces: a `!`, then `x`, then `y`.
struct BangXY;

impl fmt::Display for BangXY {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(formatter, "!")?;
		write!(formatter, "x")?;
		write!(formatter, "y")
	}
}

impl Serialize for BangXY {
	fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
		serializer.collect_str(self)
	}
}

/// Display writes `!a`, then fails.
struct BangThenFails;

impl fmt::Display for BangThenFails {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(formatter, "!a")?;
		Err(fmt::Error)
	}
}

impl Serialize for BangThenFails {
	fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
		serializer.collect_str(self)
	}
}

#[test]
fn a_key_of_three_pieces_with_a_leading_bang_matches() {
	same(&Map {
		declared: Some(1),
		entries: vec![(BangXY, 1)],
	});
}

/// A failing `Display` is the error `to_string` gives, not a panic.
#[test]
fn a_display_that_fails_after_a_bang_is_an_error_not_a_panic() {
	let message = "a Display implementation returned an error unexpectedly";
	assert_eq!(
		to_value(&BangThenFails).map_err(|error| error.to_string()),
		Err(message.to_owned())
	);
	assert_eq!(
		crate::ser_events::to_string(&BangThenFails).map_err(|error| error.to_string()),
		Err(message.to_owned())
	);
}

/// Display writes each of its pieces in turn.
struct Pieces(&'static [&'static str]);

impl fmt::Display for Pieces {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		for piece in self.0 {
			formatter.write_str(piece)?;
		}
		Ok(())
	}
}

impl Serialize for Pieces {
	fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
		serializer.collect_str(self)
	}
}

/// A key that is an enum variant holding a string.
#[derive(Serialize)]
enum Key {
	A(String),
}

#[test]
fn a_one_entry_map_with_an_enum_key_matches() {
	same(&Map {
		declared: Some(1),
		entries: vec![(Key::A("x".to_owned()), 1_u8)],
	});
}

#[test]
fn a_two_entry_map_with_a_key_of_three_pieces_matches() {
	same(&Map {
		declared: Some(2),
		entries: vec![(BangXY, 1), (BangXY, 2)],
	});
}

#[test]
fn a_key_of_two_bangs_and_a_tag_matches() {
	same(&Map {
		declared: Some(1),
		entries: vec![(Pieces(&["!", "!x"]), 1)],
	});
}

#[test]
fn a_key_that_writes_nothing_matches() {
	same(&Map {
		declared: Some(1),
		entries: vec![(Pieces(&[]), 1)],
	});
}

#[test]
fn a_key_of_two_pieces_without_a_bang_matches() {
	same(&Map {
		declared: Some(1),
		entries: vec![(Pieces(&["x", "y"]), 1)],
	});
}

/// A variant that holds a map of one entry with a plain key.
#[derive(Serialize)]
enum HoldingPlain {
	Holder(Map<&'static str>),
}

#[test]
fn a_variant_holding_a_one_entry_map_with_a_plain_key_matches() {
	same(&HoldingPlain::Holder(Map {
		declared: Some(1),
		entries: vec![("k", 1)],
	}));
}

/// A failing key after a bang is an error of the map, not a panic.
#[test]
fn a_failing_key_of_a_one_entry_map_is_an_error() {
	let message = "a Display implementation returned an error unexpectedly";
	assert_eq!(
		to_value(Map {
			declared: Some(1),
			entries: vec![(BangThenFails, 1)],
		})
		.map_err(|error| error.to_string()),
		Err(message.to_owned())
	);
}

/// A map that writes a value before any key.
struct ValueBeforeKey;

impl Serialize for ValueBeforeKey {
	fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
		use serde::ser::SerializeMap;
		let mut map = serializer.serialize_map(Some(1))?;
		map.serialize_value(&1_u8)?;
		map.end()
	}
}

#[test]
fn a_value_written_before_its_key_is_refused() {
	// yaml_serde panics on this input (value/ser.rs:393), so it is not an oracle here.
	let error = to_value(&ValueBeforeKey).expect_err("refused");
	assert_eq!(
		error.to_string(),
		"serialize_value called before serialize_key"
	);
}
