//! The form rules against an oracle over the corpus. The detectors are written here, separately from `path.rs`: a form
//! holds for a request when its detector holds on the received target (the decoded path, and for `encoded-separator` the
//! spelling as received), or on at least one reading the closure lists.

use super::*;
use crate::policy::Form;
use crate::request::path::parse;

/// Every form, in the order the oracle counts them.
const FORMS: [Form; 7] = [
	Form::DoubleSlash,
	Form::DotSegment,
	Form::EncodedSeparator,
	Form::DoubleEncoding,
	Form::EncodedControl,
	Form::TrailingDotSpace,
	Form::InvalidUtf8,
];

/// The segments of a path, each without its `;parameters`, split on both separators.
fn o_segments(bytes: &[u8]) -> Vec<&[u8]> {
	bytes
		.split(|&b| b == b'/' || b == b'\\')
		.map(|s| s.split(|&b| b == b';').next().unwrap_or(b""))
		.collect()
}

fn o_double_slash(bytes: &[u8]) -> bool {
	bytes.windows(2).any(|pair| pair == b"//")
}

fn o_dot_segment(bytes: &[u8]) -> bool {
	o_segments(bytes).iter().any(|s| *s == b"." || *s == b"..")
}

fn o_trailing_dot_space(bytes: &[u8]) -> bool {
	o_segments(bytes)
		.iter()
		.filter(|s| **s != b"." && **s != b"..")
		.any(|s| s.ends_with(b".") || s.ends_with(b" "))
}

fn o_encoded_control(bytes: &[u8]) -> bool {
	bytes.iter().any(|&b| b < 0x20 || b == 0x7f)
}

fn o_invalid_utf8(bytes: &[u8]) -> bool {
	std::str::from_utf8(bytes).is_err()
}

/// A `%2f` or `%5c` as the request spells it.
fn o_encoded_separator(raw: &str) -> bool {
	let lower = raw.to_ascii_lowercase();
	lower.contains("%2f") || lower.contains("%5c")
}

/// A `%` that survives one decoding, followed by two hex digits.
fn o_double_encoding(decoded: &[u8]) -> bool {
	decoded
		.windows(3)
		.any(|w| w[0] == b'%' && w[1..].iter().all(u8::is_ascii_hexdigit))
}

/// The forms that hold on the received target: its decoded path, and the spelling for `encoded-separator`.
fn oracle_received(form: Form, raw: &str, decoded: &[u8]) -> bool {
	match form {
		Form::DoubleSlash => o_double_slash(decoded),
		Form::DotSegment => o_dot_segment(decoded),
		Form::EncodedSeparator => o_encoded_separator(raw),
		Form::DoubleEncoding => o_double_encoding(decoded),
		Form::EncodedControl => o_encoded_control(decoded),
		Form::TrailingDotSpace => o_trailing_dot_space(decoded),
		Form::InvalidUtf8 => o_invalid_utf8(decoded),
	}
}

/// The same detector on one reading the closure lists. The spelling is not a property of a reading, so
/// `encoded-separator` holds on a reading only through the received target.
fn oracle_reading(form: Form, bytes: &[u8]) -> bool {
	match form {
		Form::EncodedSeparator => false,
		other => oracle_received(other, "", bytes),
	}
}

#[test]
#[allow(clippy::disallowed_macros)]
fn every_form_holds_exactly_when_it_holds_on_the_target_or_on_a_reading() {
	let mut pairs = 0usize;
	let mut paths = 0usize;
	let mut refused = 0usize;
	let mut exceptions = Vec::new();
	for raw in corpus() {
		let Ok(target) = parse(&raw) else {
			refused += 1;
			continue;
		};
		let Ok(readings) = target.readings() else {
			refused += 1;
			continue;
		};
		paths += 1;
		let decoded = target.decoded.clone();
		for form in FORMS {
			let expected = oracle_received(form, &raw, &decoded)
				|| readings.iter().any(|r| oracle_reading(form, &r.bytes));
			pairs += 1;
			if target.has(form) != expected {
				exceptions.push(format!("{form:?} on {raw}: has {}", !expected));
			}
		}
	}
	println!(
		"forms oracle: {paths} paths judged, {refused} refused before a form is read, {pairs} (path, form) pairs, {} exceptions",
		exceptions.len()
	);
	for line in exceptions.iter().take(5) {
		println!("{line}");
	}
	assert!(
		exceptions.is_empty(),
		"{} exceptions, the first: {:?}",
		exceptions.len(),
		exceptions.first()
	);
}
