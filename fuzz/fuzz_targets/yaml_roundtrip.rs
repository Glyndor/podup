#![no_main]

//! Fuzz the YAML writer: a tree read from the input is written, the writer
//! succeeds exactly when the library in use does, and a written text reads back
//! to the same tree. Inputs with a trigger of the differential harness are
//! skipped, so that both trees are the same.

use libfuzzer_sys::fuzz_target;
use podup_yaml::de::value_from_str;
use podup_yaml::limits::Limits;
use podup_yaml::ser_events::to_string;

#[path = "../../yaml/src/differential/triggers.rs"]
#[allow(dead_code)]
mod triggers;

fuzz_target!(|data: &[u8]| {
	let Ok(text) = std::str::from_utf8(data) else {
		return;
	};
	if !triggers::in_domain(text) || triggers::has_trigger(text) {
		return;
	}
	let Ok(value) = value_from_str(text, Limits::default()) else {
		return;
	};
	let written = to_string(&value);
	let old = yaml_serde::from_str::<yaml_serde::Value>(text);
	if let Ok(old) = old {
		assert_eq!(
			written.is_ok(),
			yaml_serde::to_string(&old).is_ok(),
			"the writer succeeds or fails as the library in use does: {text:?}"
		);
	}
	if let Ok(written) = written {
		let read_back = value_from_str(&written, Limits::default())
			.unwrap_or_else(|error| panic!("the written text does not read: {error}"));
		assert_eq!(format!("{value:?}"), format!("{read_back:?}"), "{written:?}");
	}
});
