//! The fast path, the work budget and the cost of judging, against the oracle's corpus and the helpers of the file above.

use super::*;

/// The fast path: whenever the predicate says the decoded path has one reading, the full closure yields exactly that
/// reading and no other, and the predicate is true for some of the corpus (so the claim is not vacuous).
#[test]
fn the_fast_path_predicate_implies_one_reading() {
	let mut paths = corpus();
	paths.extend(
		[
			"/", "/a", "/a/", "/a.b/c", "/.a/b", "/a./b", "/a b", "/a%2Fb", "/a%3bb", "/a%5cb",
			"/ab/c..d",
		]
		.map(str::to_string),
	);
	let mut plain = 0usize;
	for raw in &paths {
		let decoded = super::super::decode(raw.as_bytes()).0;
		if super::super::is_plain(&decoded) {
			plain += 1;
			// A plain path shows none of the forms the closure reads (`encoded-separator` and `double-encoding` are read from
			// the received target, and a plain path may hold them: `/a%2fb`).
			let target = super::super::parse(raw).expect("a plain target");
			for form in [
				crate::policy::Form::DoubleSlash,
				crate::policy::Form::DotSegment,
				crate::policy::Form::TrailingDotSpace,
				crate::policy::Form::EncodedControl,
				crate::policy::Form::InvalidUtf8,
			] {
				assert!(!target.has(form), "{raw} shows {form:?}");
			}
			let found =
				super::super::closure(&[decoded.as_slice()], super::super::MAX_VIEWS, usize::MAX)
					.expect("a closure");
			assert_eq!(
				found.readings,
				vec![super::super::Reading {
					bytes: decoded.clone(),
					climbed: false,
				}],
				"{raw}"
			);
		}
	}
	assert!(plain > 0, "the predicate never held");
}

/// The work the closure copies, measured: the largest over the corpus, over the honest long shapes, and over the
/// hostile shape of the review, with no budget. Printed for the report.
#[test]
#[allow(clippy::disallowed_macros)]
fn the_work_of_the_closure_is_measured() {
	let mut largest_corpus = 0usize;
	for raw in corpus() {
		let decoded = super::super::decode(raw.as_bytes()).0;
		let work = super::super::closure(&[decoded.as_slice()], usize::MAX, usize::MAX)
			.map_or(0, |c| c.work);
		largest_corpus = largest_corpus.max(work);
	}
	println!("largest work over the corpus: {largest_corpus} bytes");
	let honest: [(&str, String); 4] = [
		("non-ascii names", "/%e4%b8%ad%e6%96%87/".repeat(1_000)),
		("spaced names", "/my%20file.txt".repeat(1_000)),
		("dotted names", "/file.name.txt".repeat(1_000)),
		("parent steps", "/../..".repeat(2_000)),
	];
	for (name, raw) in &honest {
		let decoded = super::super::decode(raw.as_bytes()).0;
		let (len, work) = super::super::closure(&[decoded.as_slice()], usize::MAX, usize::MAX)
			.map_or((0, 0), |c| (c.readings.len(), c.work));
		println!(
			"honest {name}: {} bytes, {len} readings, work {work} bytes",
			decoded.len()
		);
	}
	let hostile = format!("/a./b%20/c%3b/d%5c/e%c0%ae/f%2f/{}", "z".repeat(14_000));
	let decoded = super::super::decode(hostile.as_bytes()).0;
	let (len, work) = super::super::closure(&[decoded.as_slice()], usize::MAX, usize::MAX)
		.map_or((0, 0), |c| (c.readings.len(), c.work));
	println!(
		"hostile review shape: {} bytes, {len} readings, work {work} bytes",
		decoded.len()
	);
}

/// The worst request the default head limit allows, and the worst the hard cap allows with `limit head-bytes off`, are
/// judged within a generous ceiling. The timing is printed for the report (`--release` gives the real numbers).
#[test]
#[allow(clippy::disallowed_macros)]
fn the_worst_request_is_judged_within_the_ceiling() {
	let rules = policy("deny a.x path=/admin\n");
	let shapes: [(&str, String, usize); 4] = [
		(
			"review shape, default limit",
			format!("/a./b%20/c%3b/d%5c/e%c0%ae/f%2f/{}", "z".repeat(14_000)),
			16_384,
		),
		(
			"spaced names, default limit",
			"/my%20file.txt".repeat(1_050),
			16_384,
		),
		(
			"spaced names, head-bytes off",
			"/my%20file.txt".repeat(69_000),
			1 << 20,
		),
		(
			"review shape, head-bytes off",
			format!("/a./b%20/c%3b/d%5c/e%c0%ae/f%2f/{}", "z".repeat(1_000_000)),
			1 << 20,
		),
	];
	for (name, raw, limit) in shapes {
		let bytes = format!("GET {raw} HTTP/1.1\r\nHost: www.example.com\r\n\r\n");
		let request = head::parse(bytes.as_bytes(), Some(limit), Some(100))
			.expect("a head within the limit")
			.expect("a whole head");
		let started = Instant::now();
		let outcome = judge(&rules, &request).map(|_| ());
		let took = started.elapsed();
		println!("{name}: judged in {took:?}, outcome {outcome:?}");
		assert!(took < std::time::Duration::from_secs(5), "{name}: {took:?}");
	}
}

/// The review shape at a mebibyte, with no budget, copies more than `WORK_WITHOUT_HEAD_LIMIT` bytes and has fewer
/// readings than the cap, so the budget is what refuses it when the policy has no head limit.
#[test]
#[allow(clippy::disallowed_macros)]
fn the_review_shape_at_a_mebibyte_is_over_the_unlimited_ceiling() {
	let raw = format!("/a./b%20/c%3b/d%5c/e%c0%ae/f%2f/{}", "z".repeat(1_000_000));
	let decoded = super::super::decode(raw.as_bytes()).0;
	let found = super::super::closure(&[decoded.as_slice()], super::super::MAX_VIEWS, usize::MAX)
		.expect("the closure with no budget");
	println!(
		"review shape at a mebibyte: {} bytes, {} readings, work {} bytes, budget with the head limit off {} bytes",
		raw.len(),
		found.readings.len(),
		found.work,
		super::super::WORK_WITHOUT_HEAD_LIMIT
	);
	assert!(
		found.readings.len() < super::super::MAX_VIEWS,
		"{} readings",
		found.readings.len()
	);
	assert!(
		found.work > super::super::WORK_WITHOUT_HEAD_LIMIT,
		"work {} bytes",
		found.work
	);
	assert!(super::super::closure(
		&[decoded.as_slice()],
		super::super::MAX_VIEWS,
		super::super::WORK_WITHOUT_HEAD_LIMIT
	)
	.is_none());
}

/// The second starting reading (the raw path with its parameters cut first) at most doubles the work of the closure. The
/// three shapes of the budget tests, the default limit, 65 KB and the hostile shape, are measured with both starts; the
/// hostile shape is still refused by the budget of the default limit (see `judge_more_tests.rs`).
#[test]
#[allow(clippy::disallowed_macros)]
fn the_second_start_at_most_doubles_the_work() {
	let shapes = [
		("default limit, 14,000 bytes", "/a%20b;".repeat(2_000)),
		("65 KB", "/a%20b;".repeat(9_285)),
		(
			"hostile, 14,050 bytes",
			format!("/a./b%20/c%3b/d%5c/e%c0%ae/f%2f/{}", "z".repeat(14_000)),
		),
	];
	for (name, raw) in shapes {
		let target = super::super::parse(&raw).expect("a target");
		let one = super::super::closure(&[target.decoded.as_slice()], usize::MAX, usize::MAX)
			.map_or(0, |found| found.work);
		let starts = target.starts().expect("the starts");
		let both: Vec<&[u8]> = starts.iter().map(Vec::as_slice).collect();
		let two =
			super::super::closure(&both, usize::MAX, usize::MAX).map_or(0, |found| found.work);
		println!(
			"{name}: work {one} bytes from the decoded start, {two} with {} starts",
			starts.len()
		);
		assert!(two <= 2 * one, "{name}: {two} against {one}");
	}
}

/// Work per byte of head, for each shape, with both starts: the figure `WORK_PER_HEAD_BYTE` is set from. The hostile
/// review shape is printed for comparison and is not honest.
#[test]
#[allow(clippy::disallowed_macros)]
fn the_work_per_byte_of_head_is_printed() {
	let units: [(&str, &str); 13] = [
		("dot", "/a./b"),
		("escaped semicolon", "/a%3bb"),
		("encoded space", "/a%20b"),
		("encoded backslash", "/a%5cb"),
		("dot, semicolon, space", "/a./b%3bc%20d"),
		("dot, semicolon, space, backslash", "/a./b%3bc%20d%5ce"),
		("the same with a literal semicolon", "/a./b;c%20d%5ce"),
		("non-ascii names", "/%e4%b8%ad%e6%96%87/"),
		("spaced names", "/my%20file.txt"),
		("dotted names", "/file.name.txt"),
		("parent steps", "/../.."),
		("literal parameters", "/a;b/c"),
		("dot segment and a parameter", "/a;./../b"),
	];
	for (name, unit) in units {
		let raw = unit.repeat(16_300 / unit.len());
		report(name, &raw);
	}
	report(
		"hostile review shape (not honest)",
		&format!("/a./b%20/c%3b/d%5c/e%c0%ae/f%2f/{}", "z".repeat(14_000)),
	);
}

/// Prints the work of the closure of `raw` (both starts) per byte of its path.
#[allow(clippy::disallowed_macros)]
fn report(name: &str, raw: &str) {
	let target = super::super::parse(raw).expect("a target");
	let starts = target.starts().expect("the starts");
	let slices: Vec<&[u8]> = starts.iter().map(Vec::as_slice).collect();
	let found = super::super::closure(&slices, usize::MAX, usize::MAX).expect("a closure");
	println!(
		"{name}: {} bytes, {} starts, {} readings, work {} bytes, {:.1} per byte",
		raw.len(),
		starts.len(),
		found.readings.len(),
		found.work,
		found.work as f64 / raw.len() as f64
	);
}
