//! The named cases of the two reviews and the behaviours pinned as they stand: the closure of the honest shapes, the
//! overlong encodings, the invalid UTF-8 and the parts the path rules do not model.

use super::super::*;
use super::{corpus, judged};
use crate::request::head;
use crate::request::judge::judge;
use crate::request::testkit::policy;

/// The named cases of the two reviews, as they stand: each is pinned by its own assertion.
#[test]
fn the_named_cases_of_the_reviews_are_refused_or_read_as_named() {
	let admin = policy("deny a.x path=/admin\n");
	for path in [
		"/admin/a%5cb/..",
		"/admin/a%5Cb/..",
		"/admin/x%5cy/..",
		"/admin/a%5cb/%2e%2e",
		"/%0aadmin",
		"/%0a%0aadmin",
		"/%0a/admin",
		"/admin%0a",
	] {
		assert!(
			judged(&admin, path, false).is_err(),
			"{path} passed the admin rule"
		);
	}
	assert!(judged(&admin, "/admin/a", false).is_ok());
	let encoded = policy("deny b.x form=encoded-separator\n");
	assert!(judged(&encoded, "/admin/a%5cb/..", false).is_err());
	let ws = policy("upgrade allow websocket /ws\n");
	for path in ["/ws/a%5cb/..", "/ws/a%5cb/../../x"] {
		assert!(judged(&ws, path, true).is_err(), "{path} was granted");
	}
	// The readings of the two reports: the admin path is among them.
	for path in ["/admin/a%5cb/..", "/%0aadmin"] {
		let target = crate::request::path::parse(path).expect("a target");
		// The reading keeps the slash a resolved `..` leaves behind: `/admin/` is `/admin` for every rule.
		assert!(
			target
				.views()
				.iter()
				.any(|v| v == b"/admin" || v == b"/admin/"),
			"{path}"
		);
	}
	// The space is kept in its own reading, and the views of `/admin` are unchanged.
	let spaced = crate::request::path::parse("/a%20b").expect("a target");
	assert!(spaced.views().contains(&b"/a b".to_vec()));
	assert_eq!(
		crate::request::path::parse("/admin")
			.expect("a target")
			.views(),
		vec![b"/admin".to_vec()]
	);
}

/// The observation of the zone review, pinned as it stands today: an `h2c/1` member is not the `h2c` the allow-any
/// rule excludes, so the upgrade is granted. Recorded, not changed.
#[test]
fn the_h2c_version_member_is_granted_by_allow_any_today() {
	let rule = policy("upgrade allow any\n");
	let bytes =
		"GET /x HTTP/1.1\r\nHost: www.example.com\r\nUpgrade: h2c/1\r\nConnection: upgrade\r\n\r\n";
	let request = head::parse(bytes.as_bytes(), Some(16_384), Some(100))
		.expect("a head")
		.expect("a whole head");
	assert!(judge(&rule, &request).is_ok());
}

/// The largest closure of the corpus, with no bound, and how many corpus paths the bound refuses.
#[test]
// The measurements and the counter-examples are printed for the report (run with `--nocapture`).
#[allow(clippy::disallowed_macros)]
fn the_largest_closure_of_the_corpus_fits_the_bound() {
	let mut largest = (0usize, String::new());
	let mut over = 0usize;
	for raw in corpus() {
		let decoded = decode(raw.as_bytes()).0;
		let size = closure(&[decoded.as_slice()], usize::MAX, usize::MAX)
			.map_or(0, |found| found.readings.len());
		if size > largest.0 {
			largest = (size, raw.clone());
		}
		if size > MAX_VIEWS {
			over += 1;
		}
	}
	println!(
		"largest closure over the corpus: {} readings ({}); paths over the bound {}; bound {}",
		largest.0, largest.1, over, MAX_VIEWS
	);
	assert_eq!(over, 0, "the bound refuses corpus paths");
}

/// The overlong encodings of ASCII bytes are read as the byte they encode, so they reach the same readings.
#[test]
fn overlong_encodings_of_ascii_are_read_as_the_byte_they_encode() {
	let admin = policy("deny a.x path=/admin\n");
	for path in [
		"/%c0%ae%c0%ae/admin",
		"/%c0%afadmin",
		"/%e0%80%ae%e0%80%ae/admin",
		"/%f0%80%80%ae%f0%80%80%ae/admin",
		"/admin%c0%af%c0%af",
	] {
		assert!(
			judged(&admin, path, false).is_err(),
			"{path} passed the admin rule"
		);
	}
	let internal = policy("deny a.x prefix=/internal/\n");
	assert!(judged(&internal, "/%c0%ae%c0%ae/internal/x", false).is_err());
	let ws = policy("upgrade allow websocket /ws\n");
	assert!(judged(&ws, "/ws/%c0%ae%c0%ae/admin", true).is_err());
	// The overlong NUL reads as a NUL, and a path with a NUL in any reading is refused as malformed.
	let refusal = judged(&admin, "/admin%c0%80", false).expect_err("the NUL is refused");
	assert_eq!(refusal.rule, "core.malformed");
	assert_eq!(
		judged(&admin, "/a%c0%80b", false)
			.expect_err("the NUL is refused")
			.rule,
		"core.malformed"
	);
	// A two-byte character that is no overlong encoding is untouched.
	assert!(judged(&admin, "/admin%c3%a9", false).is_ok());
}

/// `form=invalid-utf8` names a decoded path that is not valid UTF-8, which every overlong form is.
#[test]
fn an_invalid_utf8_path_is_refused_by_its_own_form() {
	let rule = policy("deny f.u form=invalid-utf8\n");
	for path in ["/%c0%ae", "/a%ff", "/%e0%80%ae"] {
		assert_eq!(
			judged(&rule, path, false).expect_err("refused").rule,
			"f.u",
			"{path}"
		);
	}
	assert!(judged(&rule, "/a%c3%a9", false).is_ok());
	assert!(judged(&rule, "/admin", false).is_ok());
}

/// What the path rules do not model, pinned as it stands today. Each of these passes the rule it is written against.
/// Changing that is a deliberate change of scope, and the test is where it shows.
#[test]
fn what_the_path_rules_do_not_model_passes_as_documented() {
	let admin = policy("deny a.x path=/admin\n");
	// An NTFS stream suffix names another stream of the file, not `/admin`.
	assert!(judged(&admin, "/admin::$DATA", false).is_ok());
	// A full-width solidus (U+FF0F) and a full-width full stop (U+FF0E) are neither separators nor dots here.
	assert!(judged(&admin, "/admin%ef%bc%8f", false).is_ok());
	assert!(judged(&admin, "/admin%ef%bc%8e", false).is_ok());
	// A segment of three or more dots is no dot segment.
	assert!(judged(&admin, "/x/.../admin", false).is_ok());
	// A `%u` escape is no percent escape, and the parser refuses the bare `%`.
	assert_eq!(
		judged(&admin, "/%u0061dmin", false)
			.expect_err("refused")
			.rule,
		"core.malformed"
	);
	// A deny clause compares ASCII case-insensitively, so `/ADMIN` is refused (it is in scope, not out of it).
	assert!(judged(&admin, "/ADMIN", false).is_err());
}
