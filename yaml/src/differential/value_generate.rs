//! Seeded generators of old values for the differential tests of the value
//! types. A generated value is built in the old type, and `from_old` gives the
//! same value in ours.

use super::corpus::Rng;
use super::value_mirror::Old;

const TAGS: &[&str] = &["x", "y", "reset", "!"];

/// A value nested at most `depth` levels deep.
pub(super) fn value(rng: &mut Rng, depth: usize) -> Old {
	if depth == 0 {
		return scalar(rng);
	}
	match rng.below(6) {
		2 => {
			let length = rng.below(4);
			Old::Sequence((0..length).map(|_| value(rng, depth - 1)).collect())
		}
		3 => {
			let entries = rng.below(5);
			let mut mapping = yaml_serde::Mapping::new();
			for _ in 0..entries {
				let key = if rng.below(5) == 0 {
					value(rng, depth - 1)
				} else {
					key(rng)
				};
				let entry = value(rng, depth - 1);
				mapping.insert(key, entry);
			}
			Old::Mapping(mapping)
		}
		4 => {
			let tag = TAGS[rng.below(TAGS.len())];
			Old::Tagged(Box::new(yaml_serde::value::TaggedValue {
				tag: yaml_serde::value::Tag::new(tag),
				value: value(rng, depth - 1),
			}))
		}
		_ => scalar(rng),
	}
}

/// A key: mostly from a small set, so that the same key comes back and
/// collisions happen.
pub(super) fn key(rng: &mut Rng) -> Old {
	if rng.below(10) < 8 {
		match rng.below(9) {
			0 => Old::from("a"),
			1 => Old::from("b"),
			2 => Old::from("c"),
			3 => Old::from("d"),
			4 => Old::from(1u64),
			5 => Old::from(1.0f64),
			6 => Old::from("1"),
			7 => Old::Null,
			_ => Old::from(true),
		}
	} else {
		scalar(rng)
	}
}

fn scalar(rng: &mut Rng) -> Old {
	match rng.below(5) {
		0 => Old::Null,
		1 => Old::Bool(rng.below(2) == 1),
		2 => integer(rng),
		3 => float(rng),
		_ => string(rng),
	}
}

fn integer(rng: &mut Rng) -> Old {
	match rng.below(7) {
		0 => Old::from(0u64),
		1 => Old::from(1u64),
		2 => Old::from(2u64),
		3 => Old::from(-1i64),
		4 => Old::from(i64::MIN),
		5 => Old::from(i64::MAX),
		_ => Old::from(u64::MAX),
	}
}

fn float(rng: &mut Rng) -> Old {
	const FLOATS: [f64; 10] = [
		0.0,
		-0.0,
		1.0,
		2.0,
		-1.5,
		f64::NAN,
		f64::INFINITY,
		f64::NEG_INFINITY,
		1e16,
		0.1,
	];
	Old::from(FLOATS[rng.below(FLOATS.len())])
}

fn string(rng: &mut Rng) -> Old {
	const STRINGS: [&str; 7] = ["", "a", "b", "1", "true", "<<", "é"];
	Old::from(STRINGS[rng.below(STRINGS.len())])
}
