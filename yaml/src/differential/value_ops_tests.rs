//! Seeded rounds of the value types against the old type: each operation runs
//! on the old value and on `from_old` of it, and the results are compared. A
//! failure names the seed and the round, so that it repeats.

use super::corpus::Rng;
use super::value_generate::{key, value};
use super::value_mirror::{from_old, hash_of, panic_text, Old};
use crate::number::Number;
use crate::value::{Mapping, Value};

const ROUNDS: usize = 2_000;

fn same(seed: u64, round: usize, what: &str, old: String, new: String) {
	assert_eq!(old, new, "seed {seed:#x} round {round}: {what}");
}

#[test]
fn pairs_compare_alike() {
	const SEED: u64 = 0x5EED_0005_0001;
	let mut rng = Rng::new(SEED);
	for round in 0..ROUNDS {
		let a = value(&mut rng, 4);
		let b = value(&mut rng, 4);
		let (new_a, new_b) = (from_old(&a), from_old(&b));
		same(
			SEED,
			round,
			"debug of a",
			format!("{a:?}"),
			format!("{new_a:?}"),
		);
		same(
			SEED,
			round,
			"debug of b",
			format!("{b:?}"),
			format!("{new_b:?}"),
		);
		same(
			SEED,
			round,
			"equal",
			(a == b).to_string(),
			(new_a == new_b).to_string(),
		);
		same(
			SEED,
			round,
			"partial_cmp",
			format!("{:?}", a.partial_cmp(&b)),
			format!("{:?}", new_a.partial_cmp(&new_b)),
		);
		same(
			SEED,
			round,
			"clone",
			format!("{:?}", a.clone()),
			format!("{:?}", new_a.clone()),
		);
		if new_a == new_b {
			assert_eq!(
				hash_of(&new_a),
				hash_of(&new_b),
				"seed {SEED:#x} round {round}: hash of equal values"
			);
		}
	}
}

#[test]
fn lookups_answer_alike() {
	const SEED: u64 = 0x5EED_0005_0002;
	let mut rng = Rng::new(SEED);
	for round in 0..ROUNDS {
		let old = value(&mut rng, 4);
		let new = from_old(&old);
		let old_key = key(&mut rng);
		let new_key = from_old(&old_key);
		let position = rng.below(5);
		same(
			SEED,
			round,
			"get by string",
			format!("{:?}", old.get("a")),
			format!("{:?}", new.get("a")),
		);
		same(
			SEED,
			round,
			"get by position",
			format!("{:?}", old.get(position)),
			format!("{:?}", new.get(position)),
		);
		same(
			SEED,
			round,
			"get by value",
			format!("{:?}", old.get(&old_key)),
			format!("{:?}", new.get(&new_key)),
		);
		same(
			SEED,
			round,
			"brackets by string",
			format!("{:?}", old["a"]),
			format!("{:?}", new["a"]),
		);
		same(
			SEED,
			round,
			"brackets by position",
			format!("{:?}", old[position]),
			format!("{:?}", new[position]),
		);
		same(
			SEED,
			round,
			"brackets by value",
			format!("{:?}", old[&old_key]),
			format!("{:?}", new[&new_key]),
		);
		same(
			SEED,
			round,
			"as_bool",
			format!("{:?}", old.as_bool()),
			format!("{:?}", new.as_bool()),
		);
		same(
			SEED,
			round,
			"as_i64",
			format!("{:?}", old.as_i64()),
			format!("{:?}", new.as_i64()),
		);
		same(
			SEED,
			round,
			"as_u64",
			format!("{:?}", old.as_u64()),
			format!("{:?}", new.as_u64()),
		);
		same(
			SEED,
			round,
			"as_f64",
			format!("{:?}", old.as_f64().map(f64::to_bits)),
			format!("{:?}", new.as_f64().map(f64::to_bits)),
		);
		same(
			SEED,
			round,
			"as_str",
			format!("{:?}", old.as_str()),
			format!("{:?}", new.as_str()),
		);
		same(
			SEED,
			round,
			"as_sequence",
			format!("{:?}", old.as_sequence()),
			format!("{:?}", new.as_sequence()),
		);
		same(
			SEED,
			round,
			"as_mapping",
			format!("{:?}", old.as_mapping()),
			format!("{:?}", new.as_mapping()),
		);
		same(
			SEED,
			round,
			"is_null",
			old.is_null().to_string(),
			new.is_null().to_string(),
		);
	}
}

#[test]
fn mapping_operations_in_sequence() {
	const SEED: u64 = 0x5EED_0005_0003;
	const NAMES: [&str; 6] = ["a", "b", "c", "d", "1", "k"];
	let mut rng = Rng::new(SEED);
	for round in 0..ROUNDS {
		let mut old = yaml_serde::Mapping::new();
		let mut new = Mapping::new();
		for _ in 0..rng.below(6) {
			let (old_key, old_value) = (key(&mut rng), value(&mut rng, 2));
			new.insert(from_old(&old_key), from_old(&old_value));
			old.insert(old_key, old_value);
		}
		for step in 0..30 {
			let what = format!("step {step}");
			let (old_key, old_value) = (key(&mut rng), value(&mut rng, 2));
			let (new_key, new_value) = (from_old(&old_key), from_old(&old_value));
			match rng.below(8) {
				0 => {
					let (o, n) = (
						old.insert(old_key, old_value),
						new.insert(new_key, new_value),
					);
					same(SEED, round, &what, format!("{o:?}"), format!("{n:?}"));
				}
				1 => {
					let (o, n) = (old.remove(&old_key), new.remove(&new_key));
					same(SEED, round, &what, format!("{o:?}"), format!("{n:?}"));
				}
				2 => {
					let name = NAMES[rng.below(NAMES.len())];
					let (o, n) = (old.remove(name), new.remove(name));
					same(SEED, round, &what, format!("{o:?}"), format!("{n:?}"));
				}
				3 => {
					let o = format!("{:?}", old.entry(old_key).or_insert(old_value));
					let n = format!("{:?}", new.entry(new_key).or_insert(new_value));
					same(SEED, round, &what, o, n);
				}
				4 => {
					let o = match old.get_mut(&old_key) {
						Some(slot) => {
							*slot = old_value;
							true
						}
						None => false,
					};
					let n = match new.get_mut(&new_key) {
						Some(slot) => {
							*slot = new_value;
							true
						}
						None => false,
					};
					same(SEED, round, &what, o.to_string(), n.to_string());
				}
				5 => {
					let (o, n) = (old.contains_key(&old_key), new.contains_key(&new_key));
					same(SEED, round, &what, o.to_string(), n.to_string());
				}
				6 => {
					let entries: Vec<(Old, Old)> = std::mem::take(&mut old).into_iter().collect();
					for (entry_key, entry_value) in entries {
						old.insert(entry_key, entry_value);
					}
					let entries: Vec<(Value, Value)> =
						std::mem::take(&mut new).into_iter().collect();
					for (entry_key, entry_value) in entries {
						new.insert(entry_key, entry_value);
					}
				}
				_ => {
					let nulls: Vec<Old> = old
						.iter()
						.filter(|(_, entry)| entry.is_null())
						.map(|(entry_key, _)| entry_key.clone())
						.collect();
					for entry_key in &nulls {
						old.remove(entry_key);
					}
					let nulls: Vec<Value> = new
						.iter()
						.filter(|(_, entry)| entry.is_null())
						.map(|(entry_key, _)| entry_key.clone())
						.collect();
					for entry_key in &nulls {
						new.remove(entry_key);
					}
				}
			}
			same(
				SEED,
				round,
				&format!("{what}: mapping"),
				format!("{old:?}"),
				format!("{new:?}"),
			);
			same(
				SEED,
				round,
				&format!("{what}: len"),
				old.len().to_string(),
				new.len().to_string(),
			);
		}
	}
}

#[test]
fn writes_alike() {
	const SEED: u64 = 0x5EED_0005_0004;
	let mut rng = Rng::new(SEED);
	for round in 0..ROUNDS {
		let base = value(&mut rng, 3);
		let (old_key, old_value) = (key(&mut rng), value(&mut rng, 2));
		let position = rng.below(4);
		let (mut old_copy, mut new_copy) = (base.clone(), from_old(&base));
		let old_panic = panic_text(|| {
			old_copy[old_key.clone()] = old_value.clone();
		});
		let new_panic = panic_text(|| {
			new_copy[from_old(&old_key)] = from_old(&old_value);
		});
		same(
			SEED,
			round,
			"write by key: panic",
			format!("{old_panic:?}"),
			format!("{new_panic:?}"),
		);
		same(
			SEED,
			round,
			"write by key: value",
			format!("{old_copy:?}"),
			format!("{new_copy:?}"),
		);
		let (mut old_copy, mut new_copy) = (base.clone(), from_old(&base));
		let old_panic = panic_text(|| {
			old_copy[position] = Old::from(9u64);
		});
		let new_panic = panic_text(|| {
			new_copy[position] = Value::Number(Number::from(9u64));
		});
		same(
			SEED,
			round,
			"write by position: panic",
			format!("{old_panic:?}"),
			format!("{new_panic:?}"),
		);
		same(
			SEED,
			round,
			"write by position: value",
			format!("{old_copy:?}"),
			format!("{new_copy:?}"),
		);
	}
}
