use std::collections::hash_map::DefaultHasher;

use super::*;

fn hash(number: Number) -> u64 {
	let mut hasher = DefaultHasher::new();
	number.hash(&mut hasher);
	hasher.finish()
}

fn same_as_ryu(value: f64) {
	if value.is_finite() {
		let mut buffer = ryu::Buffer::new();
		assert_eq!(
			float_text(value),
			buffer.format_finite(value),
			"bits {:#018x}",
			value.to_bits()
		);
	}
}

#[test]
fn numbers_are_written_as_recorded() {
	let cases: &[(Number, &str)] = &[
		(Number::from(0u64), "0"),
		(Number::from(-3i64), "-3"),
		(Number::from(u64::MAX), "18446744073709551615"),
		(Number::from(f64::NAN), ".nan"),
		(Number::from(f64::INFINITY), ".inf"),
		(Number::from(f64::NEG_INFINITY), "-.inf"),
		(Number::from(0.0), "0.0"),
		(Number::from(-0.0), "-0.0"),
		(Number::from(1.0), "1.0"),
		(Number::from(1.1), "1.1"),
		(Number::from(-0.5), "-0.5"),
		(Number::from(12.34), "12.34"),
		(Number::from(1000.0), "1000.0"),
		(Number::from(1e15), "1000000000000000.0"),
		(Number::from(1e16), "1e16"),
		(Number::from(1.5e16), "1.5e16"),
		(Number::from(0.001234), "0.001234"),
		(Number::from(1e-5), "0.00001"),
		(Number::from(1e-6), "1e-6"),
		(Number::from(1.234e-7), "1.234e-7"),
		(Number::from(3.402823669209385e38), "3.402823669209385e38"),
		(Number::from(f64::MAX), "1.7976931348623157e308"),
		(Number::from(5e-324), "5e-324"),
	];
	for (number, text) in cases {
		assert_eq!(number.to_string(), *text);
	}
}

#[test]
fn float_text_is_that_of_ryu_at_every_decimal_exponent() {
	for exponent in -330..=310 {
		for mantissa in ["1", "1.2345", "9.999999999999999", "5"] {
			let value: f64 = format!("{mantissa}e{exponent}").parse().expect("a float");
			same_as_ryu(value);
			same_as_ryu(-value);
		}
	}
}

#[test]
fn float_text_is_that_of_ryu_on_random_bits() {
	// xorshift64, with a fixed seed so that a failure repeats. Every mismatch
	// is counted; the first ten are printed if there are any.
	let mut state = 0x9e37_79b9_7f4a_7c15_u64;
	let mut mismatches = 0_usize;
	let mut sample = Vec::new();
	for _ in 0..500_000 {
		state ^= state << 13;
		state ^= state >> 7;
		state ^= state << 17;
		let value = f64::from_bits(state);
		if !value.is_finite() {
			continue;
		}
		let ours = float_text(value);
		let theirs = ryu::Buffer::new().format_finite(value).to_string();
		if ours != theirs {
			mismatches += 1;
			if sample.len() < 10 {
				sample.push(format!(
					"bits {:#018x} ours {ours} ryu {theirs}",
					value.to_bits()
				));
			}
		}
	}
	assert_eq!(mismatches, 0, "first ten:\n{}", sample.join("\n"));
}

#[test]
fn the_tie_at_seventeen_digits_prints_the_even_digit() {
	let value = f64::from_bits(0x4317_9085_685d_83c9);
	assert_eq!(Number::from(value).to_string(), "1658206780088562.2");
	assert_eq!(float_text(value), "1658206780088562.2");
}

/// Values whose exact decimal ends in a 5 at the digit after the shortest
/// length: `k + 0.25` and `k + 0.75` across 2^50..2^51, and `k + j/8` for odd
/// `j` across 2^49..2^50.
fn tie_corpus() -> Vec<f64> {
	let mut values = Vec::new();
	let step = (1_u64 << 50) / 4096;
	for i in 0..4096_u64 {
		let k = ((1_u64 << 50) + i * step) as f64;
		values.push(k + 0.25);
		values.push(k + 0.75);
	}
	let step = (1_u64 << 49) / 2048;
	for i in 0..2048_u64 {
		let k = ((1_u64 << 49) + i * step) as f64;
		for j in [1.0, 3.0, 5.0, 7.0] {
			values.push(k + j / 8.0);
		}
	}
	values
}

#[test]
fn ties_of_the_quarters_and_eighths_print_as_ryu() {
	let mut ties = 0_usize;
	for value in tie_corpus() {
		same_as_ryu(value);
		let scientific = format!("{value:e}");
		if let Some((mantissa, exponent)) = scientific.split_once('e') {
			let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
			if let Ok(exponent) = exponent.parse::<i32>() {
				if tie_candidate(value, &digits, exponent).is_some() {
					ties += 1;
				}
			}
		}
	}
	assert!(ties > 0, "the corpus holds no tie");
}

#[test]
fn a_candidate_is_only_taken_when_it_reads_back() {
	// Not a tie: the shortest form is exact.
	assert_eq!(tie_candidate(0.125, "125", -1), None);
	assert_eq!(tie_candidate(1.0, "1", 0), None);
}

#[test]
fn integers_report_the_kinds_that_hold_them() {
	let five = Number::from(5i32);
	assert_eq!((five.as_i64(), five.as_u64()), (Some(5), Some(5)));
	assert!(five.is_i64() && five.is_u64() && !five.is_f64() && five.is_finite());
	let negative = Number::from(-5i8);
	assert_eq!((negative.as_i64(), negative.as_u64()), (Some(-5), None));
	let large = Number::from(u64::MAX);
	assert_eq!((large.as_i64(), large.as_u64()), (None, Some(u64::MAX)));
	let float = Number::from(2.5f32);
	assert_eq!(float.as_f64(), Some(2.5));
	assert!(float.is_f64() && float.as_i64().is_none() && float.as_u64().is_none());
	assert!(Number::from(f64::NAN).is_nan() && !Number::from(f64::NAN).is_finite());
	assert!(Number::from(f64::INFINITY).is_infinite());
}

#[test]
fn equality_and_hash_agree() {
	assert_ne!(Number::from(1u8), Number::from(1.0));
	for (a, b) in [(0.0, -0.0), (f64::NAN, -f64::NAN), (1.5, 1.5)] {
		let (a, b) = (Number::from(a), Number::from(b));
		assert_eq!(a, b);
		assert_eq!(hash(a), hash(b));
	}
	assert_ne!(hash(Number::from(1.5)), hash(Number::from(2.5)));
}

#[test]
fn a_nan_is_written_as_the_yaml_spelling() {
	assert_eq!(float_text(f64::NAN), ".nan");
}

#[test]
fn infinities_are_written_as_the_yaml_spellings() {
	assert_eq!(float_text(f64::INFINITY), ".inf");
	assert_eq!(float_text(f64::NEG_INFINITY), "-.inf");
}

#[test]
fn exponent_forms_keep_their_sign() {
	assert_eq!(Number::from(-1e16).to_string(), "-1e16");
	assert_eq!(Number::from(-1.5e-7).to_string(), "-1.5e-7");
}

#[test]
fn a_carry_keeps_the_digit_count_and_raises_the_exponent() {
	assert_eq!(increment("999", 0), Some(("100".to_string(), 1)));
	assert_eq!(increment("19", 0), Some(("20".to_string(), 0)));
	assert_eq!(increment("9", 0), Some(("1".to_string(), 1)));
}

#[test]
fn numbers_are_ordered_as_before() {
	let ordered = [
		Number::from(-2i64),
		Number::from(-1i64),
		Number::from(0u64),
		Number::from(7u64),
		Number::from(f64::NEG_INFINITY),
		Number::from(-3.0),
		Number::from(1.0),
		Number::from(f64::INFINITY),
		Number::from(f64::NAN),
	];
	for pair in ordered.windows(2) {
		assert_eq!(pair[0].total_cmp(&pair[1]), Ordering::Less, "{pair:?}");
	}
	let nan = Number::from(f64::NAN);
	assert_eq!(nan.partial_cmp(&nan), Some(Ordering::Equal));
	assert_eq!(nan.partial_cmp(&Number::from(1.0)), None);
	assert_eq!(
		Number::from(1.0).partial_cmp(&Number::from(2u64)),
		Some(Ordering::Greater)
	);
}
