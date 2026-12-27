#![no_main]

//! Comparison C of the differential harness: the reader against the library in
//! use on inputs with no trigger, found by coverage. The verdict is the one of
//! `triggers::judge`, which the harness tests as well.

use libfuzzer_sys::fuzz_target;
use podup_yaml::de::value_from_str;
use podup_yaml::limits::Limits;

#[path = "../../yaml/src/differential/triggers.rs"]
#[allow(dead_code)]
mod triggers;

fn ours(text: &str) -> String {
	match value_from_str(text, Limits::default()) {
		Ok(value) => format!("ok {value:?}"),
		Err(error) => format!(
			"err {:?} {error}",
			error
				.location()
				.map(|at| (at.index(), at.line(), at.column()))
		),
	}
}

fn theirs(text: &str) -> String {
	match yaml_serde::from_str::<yaml_serde::Value>(text) {
		Ok(value) => format!("ok {value:?}"),
		Err(error) => format!(
			"err {:?} {error}",
			error
				.location()
				.map(|at| (at.index(), at.line(), at.column()))
		),
	}
}

fuzz_target!(|data: &[u8]| {
	let Ok(text) = std::str::from_utf8(data) else {
		return;
	};
	if !triggers::in_domain(text) || triggers::has_trigger(text) {
		return;
	}
	let (reader, library) = (ours(text), theirs(text));
	if let triggers::Judgement::Differ(why) = triggers::judge(text, &reader, &library) {
		panic!("{why}");
	}
});
