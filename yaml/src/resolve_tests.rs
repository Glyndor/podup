use super::Integer::{Signed, Signed128, Unsigned, Unsigned128};
use super::*;

fn strings(texts: &[&str]) {
	for text in texts {
		assert_eq!(plain(text), Resolved::String(text), "{text:?}");
	}
}

#[test]
fn the_ends_of_the_hexadecimal_and_decimal_ranges() {
	assert_eq!(integer("0xFFFFFFFFFFFFFFFF"), Some(Unsigned(u64::MAX)));
	assert_eq!(
		integer("0xFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF"),
		Some(Unsigned128(u128::MAX))
	);
	assert_eq!(integer("0xFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF"), None);
	assert_eq!(
		integer("340282366920938463463374607431768211455"),
		Some(Unsigned128(u128::MAX))
	);
	assert_eq!(
		integer("-170141183460469231731687303715884105728"),
		Some(Signed128(i128::MIN))
	);
}

#[test]
fn a_signed_integer_reads_as_a_float() {
	assert_eq!(float("-1"), Some(-1.0));
	assert_eq!(float("+1"), Some(1.0));
}

#[test]
fn nulls_and_booleans() {
	for text in ["", "~", "null", "Null", "NULL"] {
		assert_eq!(plain(text), Resolved::Null, "{text:?}");
	}
	for text in ["true", "True", "TRUE"] {
		assert_eq!(plain(text), Resolved::Bool(true), "{text:?}");
	}
	for text in ["false", "False", "FALSE"] {
		assert_eq!(plain(text), Resolved::Bool(false), "{text:?}");
	}
	strings(&["nULL", "tRue", "yes", "no", "on", "off", "y", "n"]);
	assert!(!null(""));
}

#[test]
fn integers() {
	let cases: &[(&str, Integer)] = &[
		("0", Unsigned(0)),
		("-0", Signed(0)),
		("+0", Unsigned(0)),
		("12", Unsigned(12)),
		("+12", Unsigned(12)),
		("-12", Signed(-12)),
		("0x1A", Unsigned(26)),
		("0x1a", Unsigned(26)),
		("0o17", Unsigned(15)),
		("9223372036854775807", Unsigned(9_223_372_036_854_775_807)),
		("9223372036854775808", Unsigned(9_223_372_036_854_775_808)),
		("18446744073709551615", Unsigned(u64::MAX)),
		(
			"18446744073709551616",
			Unsigned128(18_446_744_073_709_551_616),
		),
		("-9223372036854775808", Signed(i64::MIN)),
		(
			"-9223372036854775809",
			Signed128(-9_223_372_036_854_775_809),
		),
		(
			"0x10000000000000000",
			Unsigned128(18_446_744_073_709_551_616),
		),
	];
	for (text, expected) in cases {
		assert_eq!(plain(text), Resolved::Integer(*expected), "{text:?}");
		assert_eq!(integer(text), Some(*expected), "{text:?}");
	}
}

#[test]
fn spellings_outside_the_core_schema_are_strings() {
	let texts = [
		"0b101", "+0b1", "-0b1", "+0x1A", "-0x10", "+0o7", "-0o7", "0X1A", "0O17", "0x", "0o",
		"0x-1", "0x+1", "0x_", "0o8", "1_000", "12:30", "+-1", "-+1", "++1", "+", "-",
	];
	strings(&texts);
	for text in texts {
		assert_eq!(integer(text), None, "{text:?}");
	}
}

#[test]
fn leading_zeros_make_a_string() {
	strings(&["0755", "00", "-01", "+01"]);
	assert_eq!(integer("0755"), None);
	assert_eq!(float("0755"), Some(755.0));
}

#[test]
fn floats() {
	let cases: &[(&str, f64)] = &[
		(
			"340282366920938463463374607431768211456",
			3.402823669209385e38,
		),
		("1.0", 1.0),
		("1.10", 1.1),
		("1.", 1.0),
		(".5", 0.5),
		("-.5", -0.5),
		("+.5", 0.5),
		("00.5", 0.5),
		("1e3", 1000.0),
		("1E+3", 1000.0),
		(".inf", f64::INFINITY),
		(".Inf", f64::INFINITY),
		(".INF", f64::INFINITY),
		("+.inf", f64::INFINITY),
		("-.inf", f64::NEG_INFINITY),
		("-.Inf", f64::NEG_INFINITY),
		("-.INF", f64::NEG_INFINITY),
	];
	for (text, expected) in cases {
		assert_eq!(plain(text), Resolved::Float(*expected), "{text:?}");
	}
	for text in [".nan", ".NaN", ".NAN"] {
		assert!(
			matches!(plain(text), Resolved::Float(v) if v.is_nan() && v.is_sign_positive()),
			"{text:?}"
		);
	}
	strings(&[
		"1e999", "+.nan", "-.nan", "inf", "nan", "infinity", "+-.inf", ".iNf",
	]);
}
