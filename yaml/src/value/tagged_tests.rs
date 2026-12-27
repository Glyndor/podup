use std::any::Any;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::panic;

use super::*;

const TEXTS: &[&str] = &[
	"x",
	"!x",
	"!!x",
	"!",
	"!!",
	"reset",
	"!reset",
	"!override",
	" ",
	"é",
	"!é",
	"a!b",
];

fn hash<T: Hash>(value: &T) -> u64 {
	let mut hasher = DefaultHasher::new();
	value.hash(&mut hasher);
	hasher.finish()
}

fn panic_text(payload: Box<dyn Any + Send>) -> String {
	if let Some(text) = payload.downcast_ref::<&str>() {
		return (*text).to_string();
	}
	payload
		.downcast_ref::<String>()
		.cloned()
		.unwrap_or_default()
}

#[test]
fn text_is_the_old_one() {
	for &text in TEXTS {
		let (old, new) = (yaml_serde::value::Tag::new(text), Tag::new(text));
		assert_eq!(old.to_string(), new.to_string(), "{text:?}");
		assert_eq!(format!("{old:?}"), format!("{new:?}"), "{text:?}");
		assert_eq!(format!("{old:#?}"), format!("{new:#?}"), "{text:?}");
	}
}

#[test]
fn equality_and_order_of_every_pair() {
	for &a in TEXTS {
		for &b in TEXTS {
			let (old_a, new_a) = (yaml_serde::value::Tag::new(a), Tag::new(a));
			let (old_b, new_b) = (yaml_serde::value::Tag::new(b), Tag::new(b));
			let pair = format!("{a:?} and {b:?}");
			assert_eq!(old_a == old_b, new_a == new_b, "{pair}");
			assert_eq!(
				old_a.partial_cmp(&old_b),
				new_a.partial_cmp(&new_b),
				"{pair}"
			);
			assert_eq!(old_a.cmp(&old_b), new_a.cmp(&new_b), "{pair}");
		}
	}
}

#[test]
fn a_tag_compares_with_a_string() {
	for &first in TEXTS {
		for &second in TEXTS {
			let (old, new) = (yaml_serde::value::Tag::new(first), Tag::new(first));
			let owned = second.to_string();
			let pair = format!("{first:?} and {second:?}");
			assert_eq!(old == second, new == second, "{pair}");
			assert_eq!(old == owned, new == owned, "{pair}");
		}
	}
}

#[test]
fn equal_tags_hash_equally() {
	for &a in TEXTS {
		for &b in TEXTS {
			let (old_a, new_a) = (yaml_serde::value::Tag::new(a), Tag::new(a));
			let (old_b, new_b) = (yaml_serde::value::Tag::new(b), Tag::new(b));
			if new_a == new_b {
				assert_eq!(hash(&new_a), hash(&new_b), "{a:?} and {b:?}");
				assert_eq!(hash(&old_a), hash(&new_a), "{a:?}");
				assert_eq!(hash(&old_b), hash(&new_b), "{b:?}");
			}
		}
	}
}

#[test]
fn an_empty_tag_panics_as_before() {
	let old = panic::catch_unwind(|| yaml_serde::value::Tag::new(""));
	let new = panic::catch_unwind(|| Tag::new(""));
	let old = old.err().map(panic_text);
	let new = new.err().map(panic_text);
	assert!(old.is_some(), "the old tag did not panic");
	assert_eq!(old, new);
}
