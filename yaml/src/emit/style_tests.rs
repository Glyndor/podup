use super::{float32_text, requested_style};
use crate::emit::analyze::Style;
use crate::emit::{Emitter, Event};

/// The text of a document whose root is the scalar `value`, written in the
/// style `requested_style` gives it.
fn root(value: &str) -> String {
	let mut emitter = Emitter::new();
	emitter
		.emit(Event::DocumentStart)
		.expect("a document starts");
	emitter
		.emit(Event::Scalar {
			tag: None,
			value: value.to_owned(),
			style: requested_style(value),
		})
		.expect("a scalar is written");
	emitter.emit(Event::DocumentEnd).expect("a document ends");
	emitter.finish()
}

/// What the old library writes for a root string.
fn old(value: &str) -> String {
	yaml_serde::to_string(value).expect("the old library writes the string")
}

/// A xorshift generator with a fixed seed, so that a failing input can be
/// reproduced.
struct Xorshift(u64);

impl Xorshift {
	fn next_u64(&mut self) -> u64 {
		let mut x = self.0;
		x ^= x << 13;
		x ^= x >> 7;
		x ^= x << 17;
		self.0 = x;
		x
	}
}

/// One of `items`, drawn with the generator.
fn pick<T: Copy>(rng: &mut Xorshift, items: &[T]) -> T {
	items[(rng.next_u64() % items.len() as u64) as usize]
}

/// Check one `f32` against `ryu`, which the old serializer used for `f32`.
fn same_as_ryu(buffer: &mut ryu::Buffer, value: f32) {
	assert_eq!(
		float32_text(value),
		buffer.format_finite(value),
		"the bits {:#010x}",
		value.to_bits()
	);
}

#[test]
fn text_that_reads_as_another_type_is_quoted() {
	let values = [
		"", "true", "True", "null", "~", "12", "+12", "0755", "0b101", "0x1A", "-0x10", "1.10",
		"1e3", ".inf", ".nan",
	];
	for value in values {
		assert_eq!(
			requested_style(value),
			Style::SingleQuoted,
			"the input {value:?}"
		);
		assert_eq!(root(value), old(value), "the input {value:?}");
	}
}

#[test]
fn ordinary_text_stays_plain() {
	for value in ["yes", "a", "é"] {
		assert_eq!(requested_style(value), Style::Any, "the input {value:?}");
		assert_eq!(root(value), old(value), "the input {value:?}");
	}
}

#[test]
fn the_spellings_at_the_edges_are_quoted_as_before() {
	let fixed = [
		"+0b1",
		"-0b1",
		"+0x1A",
		"+0o7",
		"-0o7",
		"0b",
		"0x",
		"+0x+1",
		"0x-1",
		"--0x1",
		"0X1A",
		"0b2",
		"1_000",
		"12:30",
		"+.nan",
		"inf",
		"1e999",
		"00",
		"-01",
		"00.5",
		".",
		"-",
		"+",
		"340282366920938463463374607431768211456",
	];
	let mut cases: Vec<String> = fixed.iter().map(|text| text.to_string()).collect();
	// 32 hex digits fit in 128 bits; 33 do not. The negative limit is
	// -2^127, the value with a leading 8 and 31 zeros.
	cases.push(format!("0x{}", "f".repeat(32)));
	cases.push(format!("0x{}", "f".repeat(33)));
	cases.push(format!("-0x8{}", "0".repeat(31)));
	cases.push(format!("-0x8{}1", "0".repeat(30)));
	for value in &cases {
		assert_eq!(root(value), old(value), "the input {value:?}");
	}
}

#[test]
fn random_spellings_are_quoted_as_before() {
	const SIGNS: [&str; 3] = ["", "+", "-"];
	const PREFIXES: [&str; 6] = ["", "", "0x", "0o", "0b", "0X"];
	const ALPHABET: &[u8] = b"0123456789abcdefABCDEF._eE+-";
	let mut rng = Xorshift(0x9e37_79b9_7f4a_7c15);
	for _ in 0..20_000 {
		let mut value = String::new();
		value.push_str(pick(&mut rng, &SIGNS));
		value.push_str(pick(&mut rng, &PREFIXES));
		let length = rng.next_u64() % 41;
		for _ in 0..length {
			value.push(char::from(pick(&mut rng, ALPHABET)));
		}
		assert_eq!(root(&value), old(&value), "the input {value:?}");
	}
}

#[test]
fn text_with_a_line_feed_is_a_block() {
	for value in ["a\nb", "true\n"] {
		assert_eq!(
			requested_style(value),
			Style::Literal,
			"the input {value:?}"
		);
		assert_eq!(root(value), old(value), "the input {value:?}");
	}
}

#[test]
fn float32_text_is_that_of_the_old_library_at_the_edges() {
	let mut buffer = ryu::Buffer::new();
	let finite = [
		0.0f32,
		-0.0,
		1.0,
		1.5,
		0.1,
		1e13,
		1e14,
		1e-6,
		1e-7,
		f32::MAX,
		-f32::MAX,
		f32::MIN_POSITIVE,
		f32::from_bits(1),
	];
	for value in finite {
		same_as_ryu(&mut buffer, value);
	}
	assert_eq!(float32_text(f32::NAN), ".nan");
	assert_eq!(float32_text(f32::INFINITY), ".inf");
	assert_eq!(float32_text(f32::NEG_INFINITY), "-.inf");
}

#[test]
fn float32_text_is_that_of_ryu() {
	let mut buffer = ryu::Buffer::new();
	for exponent in 0u32..=254 {
		for mantissa in [0u32, 1, 2, 0x400000, 0x7ffffe, 0x7fffff] {
			for sign in [0u32, 1] {
				let bits = (sign << 31) | (exponent << 23) | mantissa;
				same_as_ryu(&mut buffer, f32::from_bits(bits));
			}
		}
	}
	// Random bit patterns; the ones that are NaN or infinite are not finite
	// and are left to the edge test.
	let mut rng = Xorshift(0x2545_f491_4f6c_dd1d);
	for _ in 0..200_000 {
		let value = f32::from_bits(rng.next_u64() as u32);
		if value.is_finite() {
			same_as_ryu(&mut buffer, value);
		}
	}
	for n in 0..100_000u32 {
		same_as_ryu(&mut buffer, n as f32 / 8.0);
		same_as_ryu(&mut buffer, n as f32 / 1024.0);
	}
}

#[test]
fn binary_and_octal_spellings_at_the_widths_limit_are_quoted_as_before() {
	let cases = [
		format!("0b{}", "1".repeat(128)),
		format!("0b{}", "1".repeat(129)),
		format!("0o{}", "7".repeat(42)),
		format!("0o{}", "7".repeat(43)),
	];
	for value in &cases {
		assert_eq!(root(value), old(value), "the input {value:?}");
	}
}

#[test]
fn prefixes_with_no_digits_or_upper_case_are_written_as_before() {
	for value in ["0o", "0o8", "0O17", "0B1"] {
		assert_eq!(root(value), old(value), "the input {value:?}");
	}
}
