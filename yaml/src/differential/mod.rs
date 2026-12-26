//! The old behaviour against the library in use, and what differs on purpose.

use yaml_serde::Value;

use crate::error::Error;
use crate::legacy::Legacy;
use crate::policy::{Policy, Shipped};
use crate::reader::{is_break, is_printable, Reader};
use crate::resolve::{plain_with, Integer, Resolved};

mod corpus;
mod emit_tests;
mod emit_text_tests;
mod events_corpus;
mod events_tests;
mod loader_ignored_tests;
mod loader_tests;
mod random_tests;
mod triggers;
mod typed_models;
mod typed_tests;
mod value_core_tests;
mod value_debug_tests;
mod value_edge_tests;
mod value_generate;
mod value_hash_tests;
mod value_helper_tests;
pub(crate) mod value_mirror;
mod value_ops_tests;

fn read_all<P: Policy>(input: &str) -> Result<(), Error> {
	let mut reader = Reader::with_policy::<P>(input);
	loop {
		reader.require(2)?;
		match reader.peek(0) {
			None => return Ok(()),
			Some(c) if is_break(c) => reader.skip_line(),
			Some(_) => reader.skip(),
		}
	}
}

fn old_refusal(input: &str) -> (String, usize, usize) {
	let error = yaml_serde::from_str::<Value>(input).expect_err("the old library refuses");
	let location = error.location().expect("location");
	(error.to_string(), location.line(), location.column())
}

fn refusal<P: Policy>(input: &str) -> (String, usize, usize) {
	let error = read_all::<P>(input).expect_err("refused");
	let location = error.location().expect("location");
	(error.to_string(), location.line(), location.column())
}

/// The message, index, line and column the library in use reports.
fn old_place(input: &str) -> (String, usize, usize, usize) {
	let error = yaml_serde::from_str::<Value>(input).expect_err("the old library refuses");
	let location = error.location().expect("location");
	(
		error.to_string(),
		location.index(),
		location.line(),
		location.column(),
	)
}

fn place<P: Policy>(input: &str) -> (String, usize, usize, usize) {
	let error = read_all::<P>(input).expect_err("refused");
	let location = error.location().expect("location");
	(
		error.to_string(),
		location.index(),
		location.line(),
		location.column(),
	)
}

/// Documents that are valid but for one refused character.
fn refused_documents() -> Vec<String> {
	let long = "# filler line\n".repeat(2_000);
	vec![
		"a: 1\nb: \u{1}\n".to_string(),
		"a: 1\nb: 2 # \u{1}\n".to_string(),
		"a: 1\r\nb: \u{7f}\r\n".to_string(),
		"\u{e9}: \u{1}".to_string(),
		"a: \u{fffe}".to_string(),
		format!("{long}a: \u{1}\n"),
	]
}

#[test]
fn legacy_refuses_as_the_old_library_does() {
	for input in refused_documents() {
		assert_eq!(
			refusal::<Legacy>(&input),
			old_refusal(&input),
			"{input:.60?}"
		);
	}
}

#[test]
fn legacy_checks_a_block_ahead_of_the_position_read() {
	let input = "ab\u{1}";
	let mut reader = Reader::with_policy::<Legacy>(input);
	assert!(reader.require(1).is_err());
	let mut reader = Reader::with_policy::<Shipped>(input);
	assert!(reader.require(1).is_ok());
}

#[test]
fn the_accepted_characters_are_those_of_the_old_library() {
	let edges = [
		0xd7ff, 0xe000, 0xfeff, 0xfffd, 0xfffe, 0xffff, 0x10000, 0x10ffff,
	];
	for c in (0..=0x2030).chain(edges).filter_map(char::from_u32) {
		let comment = format!("# {c}");
		assert_eq!(
			yaml_serde::from_str::<Value>(&comment).is_ok(),
			is_printable(c),
			"U+{:04X}",
			u32::from(c)
		);
	}
}

#[test]
fn a_refused_character_is_the_only_difference_in_position() {
	let input = "a: 1\nb: \u{1}\n";
	assert_eq!(
		old_refusal(input),
		(
			"control characters are not allowed at position 8".to_string(),
			1,
			1
		)
	);
	assert_eq!(
		refusal::<Shipped>(input),
		(
			"control characters are not allowed at line 2 column 4".to_string(),
			2,
			4
		)
	);
}

/// A scalar's type as one line.
fn kind_of(resolved: Resolved<'_>) -> String {
	match resolved {
		Resolved::Null => "null".into(),
		Resolved::Bool(b) => format!("bool {b}"),
		Resolved::Integer(Integer::Unsigned(n)) => format!("int {n}"),
		Resolved::Integer(Integer::Signed(n)) => format!("int {n}"),
		Resolved::Integer(_) => "wide".into(),
		Resolved::Float(f) => format!("float {f:?}"),
		Resolved::String(s) => format!("str {s:?}"),
	}
}

fn old_kind(text: &str) -> String {
	match yaml_serde::from_str::<Value>(&format!("k: {text}\n")) {
		Ok(value) => match &value["k"] {
			Value::Null => "null".into(),
			Value::Bool(b) => format!("bool {b}"),
			Value::Number(n) if n.is_f64() => {
				format!("float {:?}", n.as_f64().expect("a float"))
			}
			Value::Number(n) => format!("int {n}"),
			Value::String(s) => format!("str {s:?}"),
			other => format!("other {other:?}"),
		},
		Err(e) if e.to_string().contains("invalid type: integer") => "wide".into(),
		Err(e) => format!("err {e}"),
	}
}

const SCALARS: &[&str] = &[
	"",
	"~",
	"null",
	"Null",
	"NULL",
	"nULL",
	"true",
	"True",
	"TRUE",
	"false",
	"False",
	"FALSE",
	"tRue",
	"yes",
	"no",
	"on",
	"off",
	"y",
	"n",
	"0",
	"-0",
	"+0",
	"12",
	"+12",
	"-12",
	"0755",
	"00",
	"-01",
	"+01",
	"0x1A",
	"0x1a",
	"0X1A",
	"0o17",
	"0O17",
	"0x",
	"0x-1",
	"0x_",
	"9223372036854775807",
	"9223372036854775808",
	"18446744073709551615",
	"18446744073709551616",
	"-9223372036854775808",
	"-9223372036854775809",
	"340282366920938463463374607431768211456",
	"1.0",
	"1.10",
	"1.",
	".5",
	"-.5",
	"+.5",
	"00.5",
	"1e3",
	"1E+3",
	"1e999",
	".inf",
	".Inf",
	".INF",
	"+.inf",
	"-.inf",
	"-.Inf",
	".nan",
	".NaN",
	".NAN",
	"+.nan",
	"inf",
	"nan",
	"infinity",
	"1_000",
	"12:30",
	"0b101",
	"+0b1",
	"-0b1",
	"+0x1A",
	"-0x10",
	"+0o7",
	"-0o7",
];

#[test]
fn legacy_types_scalars_as_the_old_library_does() {
	for text in SCALARS {
		assert_eq!(
			kind_of(plain_with::<Legacy>(text)),
			old_kind(text),
			"{text:?}"
		);
	}
}

/// Every scalar whose type differs, with the old and the new type.
const RETYPED: &[(&str, &str, &str)] = &[
	("0b101", "int 5", "str \"0b101\""),
	("+0b1", "int 1", "str \"+0b1\""),
	("-0b1", "int -1", "str \"-0b1\""),
	("+0x1A", "int 26", "str \"+0x1A\""),
	("-0x10", "int -16", "str \"-0x10\""),
	("+0o7", "int 7", "str \"+0o7\""),
	("-0o7", "int -7", "str \"-0o7\""),
];

#[test]
fn a_character_error_locates_where_the_library_does() {
	for input in ["a: 1\nb: \u{1}\n", "\u{1}", "a\u{1}"] {
		assert_eq!(place::<Legacy>(input), old_place(input), "{input:?}");
	}
}

#[test]
fn a_character_error_after_a_two_byte_character_that_straddles_the_block() {
	// The two bytes of the character are at 16383 and 16384, across the block edge.
	let input = format!("{}\u{e9}\u{1}\n", "#".repeat(16_383));
	assert_eq!(place::<Legacy>(&input), old_place(&input));
	assert_eq!(
		old_place(&input),
		(
			"control characters are not allowed at position 16385".to_string(),
			0,
			1,
			1
		)
	);
}

#[test]
fn hexadecimal_past_128_bits_is_text_in_the_library() {
	let text = "0x100000000000000000000000000000000";
	assert_eq!(old_kind(text), format!("str {text:?}"));
	assert_eq!(
		kind_of(plain_with::<Shipped>(text)),
		format!("str {text:?}")
	);
}

#[test]
fn leading_zero_spellings_are_text_in_the_library_and_here() {
	for text in ["0755", "00", "-01", "+01"] {
		let expected = format!("str {text:?}");
		assert_eq!(old_kind(text), expected, "{text:?}");
		assert_eq!(kind_of(plain_with::<Shipped>(text)), expected, "{text:?}");
	}
}

/// Hexadecimal integers past 64 bits and past 128 bits.
const WIDE_HEX: &[&str] = &[
	"0x10000000000000000",
	"0xFFFFFFFFFFFFFFFFF",
	"0x100000000000000000000000000000000",
	"-0x100000000000000000000000000000000",
	"0x1FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
];

#[test]
fn wide_hexadecimal_integers_are_typed_as_the_library_types_them() {
	for text in WIDE_HEX {
		assert_eq!(
			kind_of(plain_with::<Shipped>(text)),
			old_kind(text),
			"{text:?}"
		);
	}
}

#[test]
fn a_refused_character_after_two_plain_bytes_is_at_its_own_offset() {
	assert_eq!(place::<Legacy>("ab\u{1}"), old_place("ab\u{1}"));
	assert_eq!(
		old_place("ab\u{1}").0,
		"control characters are not allowed at position 2"
	);
	let input = format!("{}\u{1}", "#".repeat(16_384));
	assert_eq!(place::<Legacy>(&input), old_place(&input));
	assert_eq!(
		old_place(&input).0,
		"control characters are not allowed at position 16384"
	);
}

#[test]
fn a_two_byte_character_is_one_character_of_two_bytes() {
	let expected = (
		crate::error::Mark {
			index: 2,
			line: 0,
			column: 1,
		},
		1,
	);
	let legacy = <Legacy as Policy>::check_characters("\u{e9}", crate::error::Mark::default());
	assert_eq!(legacy.expect("valid"), expected);
	let shipped = <Shipped as Policy>::check_characters("\u{e9}", crate::error::Mark::default());
	assert_eq!(shipped.expect("valid"), expected);
}

#[test]
fn a_valid_document_is_read_to_its_end() {
	for input in ["a: 1\nb: 2\n", "a: 1\r\n# c\r\n"] {
		assert!(read_all::<Shipped>(input).is_ok(), "{input:?}");
		assert!(read_all::<Legacy>(input).is_ok(), "{input:?}");
	}
}

#[test]
fn the_shipped_refusal_counts_its_column_in_characters() {
	assert_eq!(
		refusal::<Shipped>("\u{e9}\u{1}"),
		(
			"control characters are not allowed at line 1 column 2".to_string(),
			1,
			2
		)
	);
	assert_eq!(
		place::<Shipped>("ab\u{1}"),
		(
			"control characters are not allowed at line 1 column 3".to_string(),
			2,
			1,
			3
		)
	);
}

/// Scalars at the ends of the integer and float ranges.
const EDGE_SCALARS: &[&str] = &[
	"99999999999999999999999999999999999999999",
	"0xFFFFFFFFFFFFFFFF",
	"0xFFFFFFFFFFFFFFFFF",
	"340282366920938463463374607431768211455",
	"-170141183460469231731687303715884105728",
	"1e999",
	"1e-999",
	"-1e999",
	"-1e-999",
];

#[test]
fn edge_scalars_are_typed_as_the_library_types_them() {
	for text in EDGE_SCALARS {
		assert_eq!(
			kind_of(plain_with::<Shipped>(text)),
			old_kind(text),
			"{text:?}"
		);
	}
}

#[test]
fn float_text_writes_the_library_spellings_of_the_special_values() {
	use crate::number::float_text;
	for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -0.0] {
		assert_eq!(
			float_text(value),
			yaml_serde::Number::from(value).to_string(),
			"bits {:#018x}",
			value.to_bits()
		);
	}
	assert_eq!(float_text(f64::NAN), ".nan");
	assert_eq!(float_text(f64::INFINITY), ".inf");
	assert_eq!(float_text(f64::NEG_INFINITY), "-.inf");
	assert_eq!(float_text(-0.0), "-0.0");
}

#[test]
fn a_tiny_exponent_reads_as_zero_in_the_library_and_here() {
	assert_eq!(old_kind("1e-999"), "float 0.0");
	assert_eq!(kind_of(plain_with::<Shipped>("1e-999")), "float 0.0");
	assert_eq!(old_kind("1e999"), "str \"1e999\"");
	assert_eq!(kind_of(plain_with::<Shipped>("1e999")), "str \"1e999\"");
}

#[test]
fn wide_hexadecimal_with_a_sign_is_typed_as_the_library_types_it() {
	for text in [
		"0x10000000000000000",
		"-0x10000000000000000",
		"-0x100000000000000000000000000000000",
	] {
		assert_eq!(
			kind_of(plain_with::<Legacy>(text)),
			old_kind(text),
			"{text:?}"
		);
	}
}

#[test]
fn a_nan_against_an_integer_orders_as_the_library_orders_it() {
	use crate::number::Number;
	let ours = Number::from(f64::NAN).partial_cmp(&Number::from(1_u64));
	let theirs = yaml_serde::Number::from(f64::NAN).partial_cmp(&yaml_serde::Number::from(1_u64));
	assert_eq!(ours, theirs);
	assert_eq!(theirs, Some(std::cmp::Ordering::Greater));
}

#[test]
fn negative_floats_print_as_the_library_prints_them() {
	use crate::number::Number;
	for value in [-1e16, -1.5e-7, -0.5] {
		assert_eq!(
			Number::from(value).to_string(),
			yaml_serde::Number::from(value).to_string(),
			"{value:e}"
		);
	}
}

#[test]
fn only_the_listed_scalars_change_their_type() {
	for text in SCALARS {
		let new = kind_of(plain_with::<Shipped>(text));
		match RETYPED.iter().find(|(listed, _, _)| listed == text) {
			Some((_, old, expected)) => {
				assert_eq!(old_kind(text), *old, "{text:?}");
				assert_eq!(new, *expected, "{text:?}");
			}
			None => assert_eq!(new, old_kind(text), "{text:?}"),
		}
	}
}

#[test]
fn the_domain_counts_braces_and_bytes_at_the_limits() {
	assert!(triggers::in_domain(&"{".repeat(100)));
	assert!(!triggers::in_domain(&"{".repeat(101)));
	assert!(triggers::in_domain(&"é".repeat(32_768)));
	assert!(!triggers::in_domain(&"é".repeat(32_769)));
	assert_eq!(
		triggers::judge(&"{".repeat(101), "same", "same"),
		triggers::Judgement::LeftOut
	);
}

#[test]
fn has_trigger_reads_anchor_names_and_refused_characters() {
	for text in [
		"a: &x,1\nb: &x,2\n",
		"a: [&x 1, &x 2]\n",
		"a: \"&x\" 1\nb: \"&x\" 2\n",
		"&x &x",
		"a: \u{7f}\n",
		"a: \u{fffe}\n",
		"a: \u{ffff}\n",
	] {
		assert!(triggers::has_trigger(text), "{text:?}");
	}
	for text in [
		"a: & 1\nb: & 2\n",
		"&x &y",
		"a: 10\n",
		"a: 0\n",
		"a: &x,1\nb: &y,2\n",
	] {
		assert!(!triggers::has_trigger(text), "{text:?}");
	}
}
