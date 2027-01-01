use super::*;
use std::time::{Duration, Instant};

/// How many entries each side of the merge carries. Compared pairwise, two
/// lists of this size are over a billion string comparisons; merged by key
/// they are a fraction of a second.
const ENTRIES: usize = 20_000;

/// Merge time is judged by growth, not by the clock: the merge of `ENTRIES`
/// must take less than this many times the merge of `ENTRIES / 10`. Linear
/// growth gives about 10 and pairwise about 100, so 40 tells them apart even
/// on a slow, instrumented runner.
const MAX_GROWTH: f64 = 40.0;

/// The small merge is divided by at least this, so timer noise on a very
/// short merge cannot inflate the ratio.
const FLOOR: Duration = Duration::from_millis(1);

/// Parses both sides (outside the clock), then times the merge alone.
fn timed_merge(base: &str, over: &str) -> (Duration, crate::compose::types::Service) {
	let base_file = parse_str(base).unwrap();
	let over_file = parse_str(over).unwrap();
	let raw: serde_yaml::Value = serde_yaml::from_str(over).unwrap();
	let directives = crate::compose::tags::collect(&raw);
	let started = Instant::now();
	let out = crate::compose::extends::merge_service_tagged(
		base_file.services["web"].clone(),
		over_file.services["web"].clone(),
		directives.get("web"),
	);
	(started.elapsed(), out)
}

/// `inputs(n)` gives the base and override YAML with `n` entries each. Up to
/// five rounds run, and each round times one small merge and one full-size
/// merge, both parsing their own inputs. The fastest run of each size counts.
/// The search stops at the first round whose growth (fastest full-size over
/// fastest small, the small one floored at `FLOOR`) is under `MAX_GROWTH`, so
/// a quiet runner needs one round. A pause only fails the test if it hits the
/// full-size merge in all five rounds. Returns the full-size result of the
/// fastest run, for the caller to check.
fn merged_in_linear_time(
	inputs: impl Fn(usize) -> (String, String),
) -> crate::compose::types::Service {
	let small_n = ENTRIES / 10;
	let mut small = Duration::MAX;
	let mut best: Option<(Duration, crate::compose::types::Service)> = None;
	for _ in 0..5 {
		let (base, over) = inputs(small_n);
		small = small.min(timed_merge(&base, &over).0);
		let (base, over) = inputs(ENTRIES);
		let run = timed_merge(&base, &over);
		if best.as_ref().is_none_or(|kept| run.0 < kept.0) {
			best = Some(run);
		}
		let fastest_large = best.as_ref().expect("set in this round").0;
		if fastest_large.as_secs_f64() / small.max(FLOOR).as_secs_f64() < MAX_GROWTH {
			break;
		}
	}
	let small = small.max(FLOOR);
	let (large, out) = best.expect("the full-size merge runs at least once");
	let growth = large.as_secs_f64() / small.as_secs_f64();
	assert!(
		growth < MAX_GROWTH,
		"merging {ENTRIES} entries took {large:?} and {small_n} entries took {small:?}: \
		 growth {growth:.1}x, limit {MAX_GROWTH}x"
	);
	out
}

fn service_with(key: &str, items: impl Iterator<Item = String>) -> String {
	let mut text = format!("services:\n  web:\n    image: x\n    {key}:\n");
	for item in items {
		text.push_str(&format!("      - \"{item}\"\n"));
	}
	text
}

fn dns_inputs(n: usize) -> (String, String) {
	let base = service_with("dns", (0..n).map(|i| format!("a{i}.example")));
	// Half of the override repeats the base, half is new.
	let over = service_with("dns", (n / 2..n + n / 2).map(|i| format!("a{i}.example")));
	(base, over)
}

fn volume_inputs(n: usize) -> (String, String) {
	let base = service_with("volumes", (0..n).map(|i| format!("/h{i}:/c{i}")));
	// The override remaps the first half to another host path and adds new targets.
	let over = service_with(
		"volumes",
		(0..n + n / 2).map(|i| format!("/other{i}:/c{i}")),
	);
	(base, over)
}

fn port_inputs(n: usize) -> (String, String) {
	let base = service_with(
		"ports",
		(0..n).map(|i| format!("{}:{}", 1000 + i % 60000, i)),
	);
	let over = service_with(
		"ports",
		(0..n).map(|i| format!("{}:{}", 1000 + i % 60000, i)),
	);
	(base, over)
}

#[test]
fn two_long_dns_lists_merge_without_rescanning() {
	let out = merged_in_linear_time(dns_inputs);
	let list = out.dns.to_list();
	assert_eq!(list.len(), ENTRIES + ENTRIES / 2);
	assert_eq!(list[0], "a0.example");
	assert_eq!(list[ENTRIES], format!("a{ENTRIES}.example"));
}

#[test]
fn two_long_volume_lists_merge_by_target_without_rescanning() {
	let out = merged_in_linear_time(volume_inputs);
	assert_eq!(out.volumes.len(), ENTRIES + ENTRIES / 2);
	let first = serde_yaml::to_string(&out.volumes[0]).unwrap();
	assert!(
		first.contains("/other0"),
		"the override wins at a shared target: {first}"
	);
}

#[test]
fn two_long_lists_of_a_serialised_kind_merge_without_rescanning() {
	let out = merged_in_linear_time(port_inputs);
	assert_eq!(out.ports.len(), ENTRIES, "exact duplicates are dropped");
}
