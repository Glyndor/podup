//! The judge's cost and its budget: the budget a path gets from the head limit, the lowercase of the readings once per
//! request, and the verdict that keeps no readings. Uses the helpers of `judge_more_tests.rs`.

use super::more::judged_raw;
use super::*;
use std::cell::Cell;

use crate::request::path::{MAX_WORK, WORK_WITHOUT_HEAD_LIMIT};

/// The budget the judge gives a path, by the effective head limit of the policy: the head limit when the policy sets one,
/// `HEAD_CAP` when it turns the limit off. The head limit's maximum and `off` therefore agree, and the floor never
/// goes under.
#[test]
fn the_work_budget_follows_the_head_limit() {
	let per_byte = WORK_PER_HEAD_BYTE;
	assert_eq!(
		work_budget(&policy("limit head-bytes 16384\n")),
		16_384 * per_byte
	);
	assert_eq!(work_budget(&policy("")), 16_384 * per_byte);
	assert_eq!(
		work_budget(&policy("limit head-bytes 65536\n")),
		65_536 * per_byte
	);
	assert_eq!(
		work_budget(&policy("limit head-bytes 1048576\n")),
		crate::HEAD_CAP * per_byte
	);
	assert_eq!(
		work_budget(&policy("limit head-bytes off\n")),
		crate::HEAD_CAP * per_byte
	);
	assert_eq!(
		work_budget(&policy("limit head-bytes off\n")),
		WORK_WITHOUT_HEAD_LIMIT
	);
	assert_eq!(WORK_WITHOUT_HEAD_LIMIT, 64 * 1024 * 1024);
	assert_eq!(work_budget(&policy("limit head-bytes 1024\n")), MAX_WORK);
	let mut widest = policy("");
	widest.limits.head_bytes = Some(usize::MAX);
	assert_eq!(work_budget(&widest), usize::MAX);
}

/// The longest path the default head limit admits, with a dot segment, an escaped `;`, an encoded space and an encoded
/// backslash in every unit: 961 units of 17 bytes, 16,337 bytes, the head 16,377 bytes. It is judged, not refused.
#[test]
fn the_longest_admitted_path_is_judged() {
	let path = "/a./b%3bc%20d%5ce".repeat(961);
	assert_eq!(
		judged_raw("deny a.x path=/admin\n", &path, "", 16_384).map_err(|r| r.rule),
		Ok(())
	);
}

/// A path rule compares the path in ASCII lower case, whatever case the rule and the path are written in: the verdict is
/// the verdict of the lower-case rule and path.
#[test]
fn a_path_rule_gives_the_same_verdict_in_any_case() {
	let rules = [
		"deny a.x path=/admin\n",
		"deny a.x path=/Admin\n",
		"deny a.x prefix=/ADMIN\n",
		"deny a.x segment=Admin\n",
		"deny a.x last=ADMIN\n",
	];
	let paths = [
		"/admin",
		"/ADMIN",
		"/Admin/x",
		"/x/ADMIN",
		"/x/admin/",
		"/admin.x",
		"/x/Admin",
	];
	for rule in rules {
		for path in paths {
			assert_eq!(
				judged_raw(rule, path, "", 16_384).map_err(|r| r.rule),
				judged_raw(
					&rule.to_ascii_lowercase(),
					&path.to_ascii_lowercase(),
					"",
					16_384
				)
				.map_err(|r| r.rule),
				"{rule} {path}"
			);
		}
	}
	assert_eq!(
		judged_raw("deny a.x path=/ADMIN\n", "/Admin", "", 16_384).map_err(|r| r.rule),
		Err("a.x".to_string())
	);
}

/// The readings of a request are lowercased once for the request, not once per path clause: a policy of 1,100 path rules
/// and a path of 100 readings lowercases 100 readings in all (counted, not timed).
#[test]
fn the_readings_are_lowercased_once_per_request() {
	let mut text = String::from("limit head-bytes off\n");
	for i in 0..1_100 {
		text.push_str(&format!("deny r.{i} path=/x{i}\n"));
	}
	let rules = policy(&text);
	let path = format!("/a./b%20/c%3b/d%5c/e%c0%ae/f%2f/{}", "z".repeat(14_000));
	let bytes = format!("GET {path} HTTP/1.1\r\nHost: www.example.com\r\n\r\n");
	let request = crate::request::head::parse(bytes.as_bytes(), Some(1 << 20), Some(100))
		.expect("a head")
		.expect("a whole head");
	let lowered = Cell::new(0usize);
	assert!(judge_counting(&rules, &request, &lowered).is_ok());
	assert_eq!(
		lowered.get(),
		100,
		"the readings were lowercased {} times",
		lowered.get()
	);
}

/// The judge hands the connection a `Verdict` and nothing of the readings: the readings are dropped when the judge
/// returns, so the connection keeps at most the path bytes of its own head while it is proxied.
#[test]
fn the_verdict_keeps_no_readings() {
	let _judge: fn(&Policy, &Head) -> Result<Verdict, Refusal> = judge;
}

/// A thousand and one `script` rules over the 100-reading path, and over a path that is a script: the request is answered
/// as the rules say. The counts of the work are not pinned here (the script rules do not count their lowercase copies).
#[test]
fn a_thousand_script_rules_answer_the_long_path_and_the_listed_script_correctly() {
	let mut text = String::from("limit head-bytes off\n");
	for i in 0..1_100 {
		text.push_str(&format!("script s{i} .php /index.php\n"));
	}
	let path = format!("/a./b%20/c%3b/d%5c/e%c0%ae/f%2f/{}", "z".repeat(14_000));
	assert_eq!(
		judged_raw(&text, &path, "", 1 << 20).map_err(|r| r.rule),
		Ok(())
	);
	assert_eq!(
		judged_raw(&text, "/index.php", "", 16_384).map_err(|r| r.rule),
		Ok(())
	);
	assert_eq!(
		judged_raw(&text, "/other.php", "", 16_384).map_err(|r| r.rule),
		Err("s0".to_string())
	);
}
