use std::borrow::Cow;

use super::*;
use crate::differential::value_mirror::{both, Old};

const TEXTS: &[&str] = &[
	"null",
	"true",
	"false",
	"0",
	"1",
	"-1",
	"!x 1",
	"18446744073709551615",
	"-9223372036854775808",
	"9007199254740993",
	"1.0",
	"-0.0",
	"0.1",
	".nan",
	".inf",
	"\"\"",
	"a",
	"\"1\"",
	"\"true\"",
	"!x a",
	"[a]",
	"{}",
];

fn pairs() -> Vec<(Old, Value)> {
	TEXTS.iter().map(|text| both(text)).collect()
}

#[test]
fn from_numbers() {
	assert_eq!(
		format!("{:?}", Old::from(-1i8)),
		format!("{:?}", Value::from(-1i8))
	);
	assert_eq!(
		format!("{:?}", Old::from(i16::MIN)),
		format!("{:?}", Value::from(i16::MIN))
	);
	assert_eq!(
		format!("{:?}", Old::from(-1i32)),
		format!("{:?}", Value::from(-1i32))
	);
	assert_eq!(
		format!("{:?}", Old::from(i64::MIN)),
		format!("{:?}", Value::from(i64::MIN))
	);
	assert_eq!(
		format!("{:?}", Old::from(isize::MAX)),
		format!("{:?}", Value::from(isize::MAX))
	);
	assert_eq!(
		format!("{:?}", Old::from(u8::MAX)),
		format!("{:?}", Value::from(u8::MAX))
	);
	assert_eq!(
		format!("{:?}", Old::from(0u16)),
		format!("{:?}", Value::from(0u16))
	);
	assert_eq!(
		format!("{:?}", Old::from(7u32)),
		format!("{:?}", Value::from(7u32))
	);
	assert_eq!(
		format!("{:?}", Old::from(u64::MAX)),
		format!("{:?}", Value::from(u64::MAX))
	);
	assert_eq!(
		format!("{:?}", Old::from(usize::MAX)),
		format!("{:?}", Value::from(usize::MAX))
	);
	assert_eq!(
		format!("{:?}", Old::from(0.1f32)),
		format!("{:?}", Value::from(0.1f32))
	);
	assert_eq!(
		format!("{:?}", Old::from(f64::NAN)),
		format!("{:?}", Value::from(f64::NAN))
	);
	assert_eq!(
		format!("{:?}", Old::from(-0.0f64)),
		format!("{:?}", Value::from(-0.0f64))
	);
}

#[test]
fn from_text_bool_mapping() {
	assert_eq!(
		format!("{:?}", Old::from(true)),
		format!("{:?}", Value::from(true))
	);
	assert_eq!(
		format!("{:?}", Old::from(String::from("s"))),
		format!("{:?}", Value::from(String::from("s")))
	);
	assert_eq!(
		format!("{:?}", Old::from("s")),
		format!("{:?}", Value::from("s"))
	);
	assert_eq!(
		format!("{:?}", Old::from(Cow::Borrowed("c"))),
		format!("{:?}", Value::from(Cow::Borrowed("c")))
	);
	assert_eq!(
		format!("{:?}", Old::from(Cow::Owned::<str>("o".to_string()))),
		format!("{:?}", Value::from(Cow::Owned::<str>("o".to_string())))
	);
	assert_eq!(
		format!("{:?}", Old::from(yaml_serde::Mapping::new())),
		format!("{:?}", Value::from(Mapping::new()))
	);
	let mut old_one = yaml_serde::Mapping::new();
	old_one.insert(Old::from("a"), Old::from(1u64));
	let mut new_one = Mapping::new();
	new_one.insert(Value::from("a"), Value::from(1u64));
	assert_eq!(
		format!("{:?}", Old::from(old_one)),
		format!("{:?}", Value::from(new_one))
	);
	assert_eq!(
		format!("{:?}", Old::from("")),
		format!("{:?}", Value::from(""))
	);
}

#[test]
fn from_sequences() {
	assert_eq!(
		format!("{:?}", Old::from(vec![1, 2])),
		format!("{:?}", Value::from(vec![1, 2]))
	);
	assert_eq!(
		format!("{:?}", Old::from(&["a", "b"][..])),
		format!("{:?}", Value::from(&["a", "b"][..]))
	);
	assert_eq!(
		format!("{:?}", Old::from(Vec::<i32>::new())),
		format!("{:?}", Value::from(Vec::<i32>::new()))
	);
	assert_eq!(
		format!("{:?}", (0..3).collect::<yaml_serde::Value>()),
		format!("{:?}", (0..3).collect::<Value>())
	);
}

#[test]
fn equals_text() {
	for (old, new) in pairs() {
		for text in ["", "a", "1", "true"] {
			assert_eq!(old == text, new == text, "{old:?} and {text:?}");
			let owned = text.to_string();
			assert_eq!(old == owned, new == owned, "{old:?} and {owned:?}");
			assert_eq!(old == *text, new == *text, "{old:?} and str {text:?}");
		}
	}
}

#[test]
fn equals_bool() {
	for (old, new) in pairs() {
		assert_eq!(old == true, new == true, "{old:?}");
		assert_eq!(old == false, new == false, "{old:?}");
	}
}

macro_rules! numbers_agree {
	($old:ident, $new:ident, $old_mut:ident, $new_mut:ident, $($number:expr),* $(,)?) => {$(
		{
			let number = $number;
			assert_eq!($old == number, $new == number, "{:?} and {number:?}", $old);
			assert_eq!(&$old == number, &$new == number, "{:?} and &{number:?}", $old);
			assert_eq!(
				&mut $old_mut == number,
				&mut $new_mut == number,
				"{:?} and &mut {number:?}",
				$old
			);
		}
	)*};
}

#[test]
fn equals_numbers() {
	for (old, new) in pairs() {
		let mut old_mut = old.clone();
		let mut new_mut = new.clone();
		numbers_agree!(
			old,
			new,
			old_mut,
			new_mut,
			0i32,
			1i8,
			-1i64,
			1u8,
			u64::MAX,
			i64::MIN,
			1.0f64,
			0.0f64,
			-0.0f64,
			f64::NAN,
			0.1f32,
			0.1f64,
			9007199254740992.0f64,
		);
	}
}

#[test]
fn numeric_equality_rules_hold_in_both() {
	let (old_one, new_one) = both("1");
	let (old_float, new_float) = both("1.0");
	let (old_nan, new_nan) = both(".nan");
	assert!(old_one == 1.0f64 && new_one == 1.0f64);
	assert!(old_float != 1i32 && new_float != 1i32);
	// A NaN is built from its bits: a comparison written with `f64::NAN` is
	// refused by the compiler's lint, and the question is the same.
	let nan = f64::from_bits(0x7ff8_0000_0000_0000);
	assert!(old_nan != nan && new_nan != nan);
}

#[test]
fn every_numeric_kind_compares_as_the_old() {
	macro_rules! kinds_agree {
		($($number:expr),* $(,)?) => {$({
			let number = $number;
			let old_value = Old::from(number);
			let new_value = Value::from(number);
			let (mut old_mut, mut new_mut) = (old_value.clone(), new_value.clone());
			assert_eq!(old_value == number, new_value == number, "{number:?}");
			assert_eq!(&old_value == number, &new_value == number, "&{number:?}");
			assert_eq!(&mut old_mut == number, &mut new_mut == number, "&mut {number:?}");
		})*};
	}
	kinds_agree!(
		1i8, -1i8, 1i16, -1i16, 1i32, -1i32, 1i64, -1i64, 1isize, -1isize, 1u8, 1u16, 7u32, 1u64,
		1usize, 1.5f32, 1.5f64, 0.1f32, -2.5f64,
	);
}

#[test]
fn from_scalars_and_nested_vectors_as_the_old() {
	macro_rules! debug_agrees {
		($($old:expr => $new:expr),* $(,)?) => {$(
			assert_eq!(format!("{:?}", $old), format!("{:?}", $new), stringify!($new));
		)*};
	}
	debug_agrees!(
		Old::from(f64::INFINITY) => Value::from(f64::INFINITY),
		Old::from(f64::NEG_INFINITY) => Value::from(f64::NEG_INFINITY),
		Old::from(f32::INFINITY) => Value::from(f32::INFINITY),
		Old::from(false) => Value::from(false),
		Old::from(vec![vec![1u64, 2u64]]) => Value::from(vec![vec![1u64, 2u64]]),
	);
}

#[test]
fn collect_empty_and_strings_as_the_old() {
	assert_eq!(
		format!("{:?}", std::iter::empty::<u64>().collect::<Old>()),
		format!("{:?}", std::iter::empty::<u64>().collect::<Value>())
	);
	assert_eq!(
		format!(
			"{:?}",
			["a", "b"].into_iter().map(String::from).collect::<Old>()
		),
		format!(
			"{:?}",
			["a", "b"].into_iter().map(String::from).collect::<Value>()
		)
	);
}
