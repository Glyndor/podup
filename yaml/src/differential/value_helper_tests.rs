//! Tests of the differential helpers themselves: the generator's depth promise
//! and base case, and the mirror's readings of payloads, boundaries and block
//! documents.

use super::corpus::Rng;
use super::value_generate::value;
use super::value_mirror::{both, old, panic_text, Old};

/// The nesting of an old value: a scalar is 0, a container one more than its
/// deepest element, a key included.
fn depth_of(value: &Old) -> usize {
	match value {
		Old::Sequence(elements) => 1 + elements.iter().map(depth_of).max().unwrap_or(0),
		Old::Mapping(mapping) => {
			1 + mapping
				.iter()
				.map(|(key, entry)| depth_of(key).max(depth_of(entry)))
				.max()
				.unwrap_or(0)
		}
		Old::Tagged(tagged) => 1 + depth_of(&tagged.value),
		_ => 0,
	}
}

#[test]
fn generated_depth_zero_is_a_scalar() {
	let mut rng = Rng::new(0x5EED_0005_0007);
	for round in 0..500 {
		let generated = value(&mut rng, 0);
		assert_eq!(depth_of(&generated), 0, "round {round}: {generated:?}");
	}
}

#[test]
fn generated_depth_is_at_most_the_argument() {
	let mut rng = Rng::new(0x5EED_0005_0009);
	let mut containers = 0_usize;
	for depth in 0..=4 {
		for round in 0..300 {
			let generated = value(&mut rng, depth);
			let measured = depth_of(&generated);
			assert!(
				measured <= depth,
				"depth {depth} round {round}: measured {measured} in {generated:?}"
			);
			if measured > 0 {
				containers += 1;
			}
		}
	}
	assert!(containers > 0, "no container was generated");
}

#[test]
fn panic_text_reads_each_payload_kind() {
	assert_eq!(
		panic_text(|| std::panic::panic_any(42u32)),
		Some(String::new())
	);
	assert_eq!(panic_text(|| panic!("plain")), Some("plain".to_string()));
	assert_eq!(
		panic_text(|| panic!("formatted {}", 1)),
		Some("formatted 1".to_string())
	);
	assert_eq!(panic_text(|| {}), None);
}

#[test]
fn integers_at_the_u64_boundary_as_the_old() {
	let text = "18446744073709551616";
	assert!(
		yaml_serde::from_str::<Old>(text).is_err(),
		"the old type reads an integer beyond u64"
	);
	assert!(
		panic_text(|| {
			old(text);
		})
		.is_some(),
		"the mirror's reading of an integer beyond u64 did not panic"
	);
	let (old_max, new_max) = both("18446744073709551615");
	assert_eq!(format!("{old_max:?}"), format!("{new_max:?}"), "u64::MAX");
}

#[test]
fn block_documents_mirror_as_the_old() {
	for text in ["a: 1\nb: 2\n", "- 1\n- 2\n"] {
		let (old_value, new_value) = both(text);
		assert_eq!(
			format!("{old_value:?}"),
			format!("{new_value:?}"),
			"{text:?}"
		);
		assert_eq!(
			format!("{old_value:#?}"),
			format!("{new_value:#?}"),
			"{text:?}"
		);
	}
}
