#![no_main]

//! Fuzz the reader of an ingress policy. Whatever the text, it must not panic,
//! and a policy it accepts keeps its rules sorted and its client table bounded.

use libfuzzer_sys::fuzz_target;
use podup_ingress::policy::{Policy, Source, SourceKind};

fuzz_target!(|data: &[u8]| {
	let Ok(text) = std::str::from_utf8(data) else {
		return;
	};
	let source = Source {
		name: "fuzz",
		text,
		kind: SourceKind::File,
	};
	let Ok(policy) = Policy::compose(&[source]) else {
		return;
	};
	assert!(policy.denies.windows(2).all(|two| two[0].id < two[1].id));
	assert!(policy.limits.client_table >= 16);
});
