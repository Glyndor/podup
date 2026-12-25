#![no_main]

//! Fuzz the request path of the ingress filter. Whatever the bytes, nothing panics, and a head that is sent on
//! ends where it says and carries no bare line end.

use libfuzzer_sys::fuzz_target;
use podup_ingress::policy::{Policy, Source, SourceKind};
use podup_ingress::request::{head, judge, upstream};

const POLICY: &str = "podup-ingress 1\nlisten 1\nupstream a 1\nunlisted-host pass\nupgrade allow any\ndeny a.x form=dot-segment\nscript s .php /index.php\n";

fuzz_target!(|data: &[u8]| {
	let source = Source {
		name: "fuzz",
		text: POLICY,
		kind: SourceKind::File,
	};
	let Ok(policy) = Policy::compose(&[source]) else {
		return;
	};
	let Ok(Some(request)) = head::parse(data, Some(16_384), Some(100)) else {
		return;
	};
	assert!(request.consumed <= data.len());
	let Ok(verdict) = judge::judge(&policy, &request) else {
		return;
	};
	let out = match upstream::head(
		&policy,
		&verdict,
		&request,
		std::net::Ipv4Addr::LOCALHOST.into(),
	) {
		Ok(out) => out,
		Err(refusal) => {
			// A refusal is a valid outcome for arbitrary bytes. The head writer refuses only a trusted peer's
			// ambiguous `X-Forwarded-Proto`, as `core.malformed` (400); anything else is a bug.
			assert_eq!(refusal.rule, "core.malformed");
			assert_eq!(refusal.status, 400);
			return;
		}
	};
	assert!(out.ends_with(b"\r\n\r\n"));
	for (at, byte) in out.iter().enumerate() {
		if *byte == b'\n' {
			let before = at.checked_sub(1).and_then(|previous| out.get(previous));
			assert_eq!(before, Some(&b'\r'));
		}
		if *byte == b'\r' {
			assert_eq!(out.get(at + 1), Some(&b'\n'));
		}
	}
	let blank = out.windows(4).position(|w| w == b"\r\n\r\n");
	assert_eq!(blank, Some(out.len() - 4));
});
