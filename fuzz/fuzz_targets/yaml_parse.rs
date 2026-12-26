#![no_main]

//! Fuzz the YAML reader on arbitrary bytes: no panic and no hang, under the
//! default limits and under the compose limits.

use libfuzzer_sys::fuzz_target;
use podup_yaml::de::{ignored_from_str, value_from_str};
use podup_yaml::limits::Limits;

fuzz_target!(|data: &[u8]| {
	if let Ok(text) = std::str::from_utf8(data) {
		let _ = value_from_str(text, Limits::default());
		let _ = value_from_str(text, Limits::compose());
		let _ = ignored_from_str(text, Limits::compose());
	}
});
