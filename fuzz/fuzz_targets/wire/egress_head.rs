#![no_main]

//! Fuzz the reader of a proxy request head. Whatever the bytes, it must not
//! panic, it must not take more than the head limit, and the head it builds
//! to send on must hold no line a client could have slipped in.

use libfuzzer_sys::fuzz_target;
use podup_egress::head::{parse, Kind, MAX_HEAD};

fuzz_target!(|data: &[u8]| {
	let Ok(Some(request)) = parse(data) else {
		return;
	};
	assert!(request.consumed <= data.len());
	assert!(request.consumed <= MAX_HEAD);
	assert!(request.port != 0);
	match request.kind {
		Kind::Connect => assert!(request.upstream.is_empty()),
		Kind::Http => {
			let head = &request.upstream;
			assert!(head.ends_with(b"\r\n\r\n"));
			assert!(!head.contains(&0));
			for (at, byte) in head.iter().enumerate() {
				if *byte == b'\n' {
					assert!(at > 0 && head[at - 1] == b'\r');
				}
				if *byte == b'\r' {
					assert!(head.get(at + 1) == Some(&b'\n'));
				}
			}
			let blank = head.windows(4).position(|window| window == b"\r\n\r\n");
			assert_eq!(blank, Some(head.len() - 4));
		}
	}
});
