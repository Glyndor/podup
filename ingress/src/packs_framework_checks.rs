//! The checks the framework packs share: a pack composes on the baseline, its optional file composes with both, and its
//! inventory lists each advisory or class of problem once and names only rules that exist.

use std::collections::BTreeSet;

use super::{baseline, operator, P0};
use crate::packs::{find, DEFAULT_BASELINE};
use crate::policy::{Policy, Source, SourceKind};

/// The classes an inventory row may carry.
const CLASSES: [&str; 4] = [
	"prevented-under-conditions",
	"mitigated",
	"unsupported",
	"insufficient-evidence",
];

/// The severities an advisory row may carry.
const SEVERITIES: [&str; 4] = ["critical", "high", "medium", "low"];

/// The ids of the deny, strip, script and allow-method lines of a rules file, in the order they are written.
pub(super) fn written_ids(text: &str) -> Vec<&str> {
	text.lines()
		.map(str::trim_start)
		.filter_map(|line| {
			let mut words = line.split_ascii_whitespace();
			let keyword = words.next()?;
			if matches!(keyword, "deny" | "strip" | "script" | "allow-method") {
				words.next()
			} else {
				None
			}
		})
		.collect()
}

/// A pack's rules as a source of its own kind.
pub(super) fn pack_source<'a>(name: &'a str, text: &'a str) -> Source<'a> {
	Source {
		name,
		text,
		kind: SourceKind::Pack,
	}
}

/// The optional file of a pack, read as an operator's file.
pub(super) fn optional_source(text: &str) -> Source<'_> {
	Source {
		name: "optional",
		text,
		kind: SourceKind::File,
	}
}

/// The ids the baseline writes.
fn baseline_ids() -> Vec<&'static str> {
	written_ids(
		find("baseline", DEFAULT_BASELINE)
			.expect("the baseline")
			.rules,
	)
}

/// Composes the operator's policy with the baseline and the pack `name`, checks that every rule the pack writes starts
/// with `prefix`, and returns the policy.
pub(super) fn compose_pack(name: &str, prefix: &str, rules: &str) -> Policy {
	let policy = Policy::compose(&[operator(P0), baseline(), pack_source(name, rules)])
		.expect("the pack composes on the baseline");
	let written = written_ids(rules);
	assert!(
		written.iter().all(|id| id.starts_with(prefix)),
		"{written:?}"
	);
	policy
}

/// Composes the optional file as an operator's file with the baseline and the pack `name`. The file writes `count`
/// rules, each with `prefix`, none of them a rule of the pack or of the baseline, and each one is in the policy.
pub(super) fn check_optional(name: &str, prefix: &str, rules: &str, optional: &str, count: usize) {
	let written = written_ids(optional);
	assert_eq!(written.len(), count);
	let unique: BTreeSet<&str> = written.iter().copied().collect();
	assert_eq!(
		unique.len(),
		written.len(),
		"the optional file writes a rule id twice"
	);
	let mut taken = written_ids(rules);
	taken.extend(baseline_ids());
	for id in &written {
		assert!(id.starts_with(prefix), "{id}");
		assert!(!taken.contains(id), "{id} repeats a rule of a pack");
	}
	let policy = Policy::compose(&[
		optional_source(optional),
		baseline(),
		pack_source(name, rules),
	])
	.expect("the file composes with both packs");
	// The optional file leaves the rules of the baseline and of the pack in force: it may not except one of them.
	assert!(
		policy.excepted.is_empty(),
		"the optional file excepts a rule: {:?}",
		policy.excepted
	);
	let kept = [baseline_ids(), written_ids(rules), written].concat();
	for id in kept {
		assert!(holds(&policy, id), "{id} is not in the policy");
	}
}

/// Whether a test of this name is written in a file of `ingress/tests`, read when the check runs.
fn test_exists(name: &str) -> bool {
	let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
	let needle = format!("fn {name}(");
	std::fs::read_dir(dir)
		.expect("ingress/tests")
		.flatten()
		.any(|entry| std::fs::read_to_string(entry.path()).is_ok_and(|text| text.contains(&needle)))
}

/// Whether the id is a published advisory id: `GHSA-` and three groups of four lower case letters or digits.
fn is_advisory_id(id: &str) -> bool {
	let parts: Vec<&str> = id
		.strip_prefix("GHSA-")
		.unwrap_or_default()
		.split('-')
		.collect();
	parts.len() == 3
		&& parts.iter().all(|p| {
			p.len() == 4
				&& p.bytes()
					.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
		})
}

/// Whether the text is a date written YYYY-MM-DD that names a day of the calendar.
pub(super) fn is_date(text: &str) -> bool {
	let bytes = text.as_bytes();
	bytes.len() == 10
		&& bytes.iter().enumerate().all(|(at, byte)| {
			if at == 4 || at == 7 {
				*byte == b'-'
			} else {
				byte.is_ascii_digit()
			}
		})
		&& is_real_day(text)
}

/// Whether a text of the shape YYYY-MM-DD names a day of the calendar: a month from 01 to 12, and a day the month has.
/// Called only once the shape holds, so the slices are digits.
fn is_real_day(text: &str) -> bool {
	let year: u32 = text[0..4].parse().unwrap_or(0);
	let month: u32 = text[5..7].parse().unwrap_or(0);
	let day: u32 = text[8..10].parse().unwrap_or(0);
	(1..=12).contains(&month) && (1..=days_in_month(year, month)).contains(&day)
}

/// The days of a month: February has 29 in a leap year.
fn days_in_month(year: u32, month: u32) -> u32 {
	match month {
		2 if year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400)) => {
			29
		}
		2 => 28,
		4 | 6 | 9 | 11 => 30,
		_ => 31,
	}
}

/// Checks an inventory of `rows` rows of eight tab-separated fields. A row with an advisory id is listed once by that id,
/// a row without one by its class of problem, the last field. Each class is one of four. A row names rules exactly when
/// its class acts. Each name is a rule of the baseline, the pack or the optional file, or one of the two settings. Each
/// rule the pack or the optional file writes is named by a row.
pub(super) fn check_inventory(coverage: &str, rules: &str, optional: &str, rows: usize) {
	let mut known = written_ids(rules);
	known.extend(written_ids(optional));
	known.extend(baseline_ids());
	let mut in_force = written_ids(rules);
	in_force.extend(baseline_ids());
	let table: Vec<Vec<&str>> = coverage
		.lines()
		.filter(|line| !line.starts_with('#'))
		.map(|line| line.split('\t').collect())
		.collect();
	assert_eq!(table.len(), rows);
	let mut seen = BTreeSet::new();
	let mut named = Vec::new();
	for row in &table {
		assert_eq!(row.len().clamp(8, 9), row.len(), "{row:?}");
		if row.len() == 9 && row[3].starts_with("prevented") {
			assert!(
				test_exists(row[8]),
				"{} names no test in ingress/tests: {}",
				row[7],
				row[8]
			);
		}
		let id = row[0];
		if id == "-" {
			assert_eq!(
				(row[1], row[2]),
				("-", "-"),
				"a row without an advisory id has no date or severity"
			);
		} else {
			assert!(is_advisory_id(id), "{id} is not a GHSA id");
			assert!(is_date(row[1]), "{id} has the date {}", row[1]);
			assert!(
				SEVERITIES.contains(&row[2]),
				"{id} has the severity {}",
				row[2]
			);
		}
		let key = if id == "-" { row[7] } else { id };
		assert!(seen.insert(key), "{key} is listed twice");
		let class = row[3];
		assert!(CLASSES.contains(&class), "{key} has the class {class}");
		let names: Vec<&str> = if row[4] == "-" {
			Vec::new()
		} else {
			row[4].split(',').collect()
		};
		let acts = class == "prevented-under-conditions" || class == "mitigated";
		if acts {
			assert!(
				row[6] != "-" && !row[6].trim().is_empty(),
				"{key} states no condition"
			);
		}
		assert_eq!(
			!names.is_empty(),
			acts,
			"{key} names {names:?} as a {class}"
		);
		for name in &names {
			let setting = *name == "setting:public-host" || *name == "setting:limit";
			assert!(
				setting || known.contains(name),
				"{key} names the unknown rule {name}"
			);
		}
		assert!(
			row[5] == "-" || row[5] == "needs-configuration",
			"{key} has the configuration {}",
			row[5]
		);
		// A row that names a rule the pack does not hold needs configuration: the optional file's rules are in force
		// only when the operator copies them. A `setting:` name is a line of the operator's own policy, not a rule of
		// a pack, and asks for nothing.
		let named_rules: Vec<&str> = names
			.iter()
			.copied()
			.filter(|name| !name.starts_with("setting:"))
			.collect();
		if acts
			&& !named_rules.is_empty()
			&& !named_rules.iter().all(|name| in_force.contains(name))
		{
			assert_eq!(
				row[5], "needs-configuration",
				"{key} names a rule the pack does not hold, so it needs configuration"
			);
		}
		named.extend(names);
	}
	for id in written_ids(rules).into_iter().chain(written_ids(optional)) {
		assert!(named.contains(&id), "no row names the rule {id}");
	}
}

/// Whether the policy holds a rule of any kind with the id.
fn holds(policy: &Policy, id: &str) -> bool {
	policy.denies.iter().any(|rule| rule.id == id)
		|| policy.strips.iter().any(|rule| rule.id == id)
		|| policy.scripts.iter().any(|rule| rule.id == id)
		|| policy.methods.iter().any(|rule| rule.id == id)
}

/// Checks that near names and versions of the pack `name` at `version` find nothing: another case, padded, a version
/// one step on, or a version with a suffix.
pub(super) fn check_near(name: &str, version: &str) {
	assert!(
		find(name, version).is_some(),
		"the pack {name} at {version} is not shipped"
	);
	let names = [
		name.to_ascii_uppercase(),
		format!("{name} "),
		format!(" {name}"),
		format!("{name}x"),
	];
	let versions = [
		format!("{version} "),
		format!("{version}.1"),
		format!("v{version}"),
		"2.0.0".to_string(),
		String::new(),
	];
	for near_name in &names {
		assert!(
			find(near_name, version).is_none(),
			"find({near_name:?}, {version:?}) matched a pack"
		);
	}
	for near_version in &versions {
		assert!(
			find(name, near_version).is_none(),
			"find({name:?}, {near_version:?}) matched a pack"
		);
	}
}

/// Checks that every rule the pack writes can be excepted: the rule leaves the policy and is listed as excepted with its
/// reason, and the same line without the pack is refused.
pub(super) fn check_except(name: &str, rules: &str) {
	for id in written_ids(rules) {
		let line = format!("{P0}except {id} test\n");
		let policy = Policy::compose(&[operator(&line), baseline(), pack_source(name, rules)])
			.expect("the excepted pack composes");
		assert!(!holds(&policy, id), "{id} is still in the policy");
		assert_eq!(policy.excepted, vec![(id.to_string(), "test".to_string())]);
		let alone = Policy::compose(&[operator(&line), baseline()])
			.expect_err("an except of a rule no source writes is refused");
		assert_eq!(alone.reason, format!("except names an unknown rule: {id}"));
	}
}

#[test]
#[should_panic(expected = "no row names the rule next.only-get")]
fn an_allow_method_rule_of_a_pack_needs_an_inventory_row() {
	let coverage = "-\t-\t-\tunsupported\t-\t-\tno request property names the flaw\tsome flaw\n";
	check_inventory(
		coverage,
		"podup-ingress 1\nallow-method next.only-get GET\n",
		"podup-ingress 1\n",
		1,
	);
}

#[test]
fn an_allow_method_rule_of_the_optional_file_is_held_by_the_policy() {
	check_optional(
		"next",
		"next.",
		"podup-ingress 1\n",
		&format!("{P0}allow-method next.only-get GET\n"),
		1,
	);
}

#[test]
#[should_panic(expected = "the pack nosuch at 1.0.0 is not shipped")]
fn check_near_refuses_a_pack_that_is_not_shipped() {
	check_near("nosuch", "1.0.0");
}

#[test]
fn a_pack_line_with_a_leading_blank_is_seen_by_written_ids() {
	assert_eq!(
		written_ids("podup-ingress 1\n\tdeny next.sneaky header=x\n"),
		["next.sneaky"]
	);
}

#[test]
#[should_panic(expected = "no row names the rule next.sneaky")]
fn a_pack_rule_written_after_a_blank_needs_an_inventory_row() {
	let coverage = "-\t-\t-\tunsupported\t-\t-\tno request property names the flaw\tsome flaw\n";
	check_inventory(
		coverage,
		"podup-ingress 1\n\tdeny next.sneaky header=x\n",
		"podup-ingress 1\n",
		1,
	);
}

#[test]
#[should_panic(expected = "GHSA-c4j6-fc7j-m34r is listed twice")]
fn an_inventory_listing_an_advisory_twice_is_refused() {
	let row = "GHSA-c4j6-fc7j-m34r\t2026-05-11\thigh\tunsupported\t-\t-\tsummary\tflaw\n";
	check_inventory(
		&format!("{row}{row}"),
		"podup-ingress 1\n",
		"podup-ingress 1\n",
		2,
	);
}

#[test]
#[should_panic(expected = "names [\"next.resume\"] as a unsupported")]
fn an_unsupported_row_that_names_a_rule_is_refused() {
	let coverage =
		"GHSA-c4j6-fc7j-m34r\t2026-05-11\thigh\tunsupported\tnext.resume\t-\tsummary\tflaw\n";
	check_inventory(
		coverage,
		"podup-ingress 1\ndeny next.resume header=x\n",
		"podup-ingress 1\n",
		1,
	);
}

#[test]
#[should_panic(expected = "names the unknown rule next.resum")]
fn an_inventory_row_naming_an_unknown_rule_is_refused() {
	let coverage = "GHSA-c4j6-fc7j-m34r\t2026-05-11\thigh\tprevented-under-conditions\tnext.resum\tneeds-configuration\tsummary\tflaw\n";
	check_inventory(
		coverage,
		"podup-ingress 1\ndeny next.resume header=x\n",
		"podup-ingress 1\n",
		1,
	);
}

#[test]
#[should_panic(expected = "next.resume repeats a rule of a pack")]
fn an_optional_file_repeating_a_pack_rule_is_refused() {
	check_optional(
		"next",
		"next.",
		"podup-ingress 1\ndeny next.resume header=x\n",
		"podup-ingress 1\ndeny next.resume header=x\n",
		1,
	);
}

#[test]
fn a_pack_line_with_a_tab_after_the_keyword_is_seen_by_written_ids() {
	assert_eq!(
		written_ids("podup-ingress 1\ndeny\tnext.sneaky\theader=x\n"),
		["next.sneaky"]
	);
}

#[test]
#[should_panic(expected = "states no condition")]
fn a_row_that_states_no_condition_is_refused() {
	let coverage =
		"GHSA-c4j6-fc7j-m34r\t2026-05-11\thigh\tprevented-under-conditions\tnext.no-upgrade\tneeds-configuration\t-\thas upgrades\n";
	check_inventory(
		coverage,
		"podup-ingress 1\n",
		"podup-ingress 1\ndeny next.no-upgrade upgrade\n",
		1,
	);
}

#[test]
#[should_panic(expected = "base.dot-segment repeats a rule of a pack")]
fn an_optional_file_repeating_a_baseline_rule_is_refused() {
	check_optional(
		"next",
		"base.",
		"podup-ingress 1\n",
		"podup-ingress 1\ndeny base.dot-segment form=dot-segment\n",
		1,
	);
}

#[test]
#[should_panic(expected = "the optional file writes a rule id twice")]
fn an_optional_file_writing_one_id_twice_is_refused() {
	check_optional(
		"next",
		"next.",
		"podup-ingress 1\n",
		"podup-ingress 1\ndeny next.a header=x\ndeny next.a header=y\n",
		2,
	);
}

#[test]
#[should_panic(expected = "assertion `left == right` failed")]
fn an_optional_file_writing_fewer_rules_than_counted_is_refused() {
	check_optional(
		"next",
		"next.",
		"podup-ingress 1\n",
		"podup-ingress 1\ndeny next.a header=x\n",
		2,
	);
}

#[test]
#[should_panic(expected = "some flaw is listed twice")]
fn two_rows_without_an_advisory_id_and_the_same_flaw_are_refused() {
	let row = "-\t-\t-\tunsupported\t-\t-\tno request property names the flaw\tsome flaw\n";
	check_inventory(
		&format!("{row}{row}"),
		"podup-ingress 1\n",
		"podup-ingress 1\n",
		2,
	);
}

#[test]
fn an_id_that_is_not_a_published_advisory_is_refused() {
	assert!(is_advisory_id("GHSA-c4j6-fc7j-m34r"));
	for id in ["GHSA-C4J6-FC7J-M34R", "CVE-2026-1234", "GHSA-c4j6-fc7j-m34"] {
		assert!(!is_advisory_id(id), "{id}");
	}
}

#[test]
fn a_date_is_a_real_calendar_day() {
	for (text, real) in [
		("2026-05-11", true),
		("2028-02-29", true),
		("2026-02-28", true),
		("2026-02-31", false),
		("2026-02-30", false),
		("2026-04-31", false),
		("2026-13-01", false),
		("2026-05-32", false),
	] {
		assert_eq!(is_date(text), real, "{text}");
	}
}

#[test]
#[should_panic(expected = "names the unknown rule setting:public-port")]
fn an_inventory_row_naming_the_public_port_setting_is_refused() {
	let coverage = "GHSA-c4j6-fc7j-m34r\t2026-05-11\thigh\tprevented-under-conditions\tsetting:public-port\tneeds-configuration\tsummary\tflaw\n";
	check_inventory(coverage, "podup-ingress 1\n", "podup-ingress 1\n", 1);
}

#[test]
#[should_panic(expected = "names the unknown rule setting:foo")]
fn an_inventory_row_naming_an_unknown_setting_is_refused() {
	let coverage = "GHSA-c4j6-fc7j-m34r\t2026-05-11\thigh\tprevented-under-conditions\tsetting:foo\tneeds-configuration\tsummary\tflaw\n";
	check_inventory(coverage, "podup-ingress 1\n", "podup-ingress 1\n", 1);
}

#[test]
#[should_panic(expected = "has the configuration always")]
fn a_configuration_column_that_says_always_is_refused() {
	let coverage =
		"-\t-\t-\tunsupported\t-\talways\tno request property names the flaw\tsome flaw\n";
	check_inventory(coverage, "podup-ingress 1\n", "podup-ingress 1\n", 1);
}

#[test]
#[should_panic(expected = "names [] as a prevented-under-conditions")]
fn a_prevention_that_names_no_rule_is_refused() {
	let coverage = "GHSA-c4j6-fc7j-m34r\t2026-05-11\thigh\tprevented-under-conditions\t-\tneeds-configuration\tsummary\tflaw\n";
	check_inventory(coverage, "podup-ingress 1\n", "podup-ingress 1\n", 1);
}

#[test]
#[should_panic(expected = "names a rule the pack does not hold")]
fn a_mitigated_row_that_names_an_optional_rule_needs_configuration() {
	let coverage =
		"GHSA-c4j6-fc7j-m34r\t2026-05-11\thigh\tmitigated\tnext.no-vendor\t-\tsummary\tflaw\n";
	check_inventory(
		coverage,
		"podup-ingress 1\n",
		"podup-ingress 1\ndeny next.no-vendor segment=vendor\n",
		1,
	);
}

#[test]
#[should_panic(expected = "names a rule the pack does not hold")]
fn a_row_that_names_an_in_force_rule_and_an_optional_one_needs_configuration() {
	let coverage = "GHSA-c4j6-fc7j-m34r\t2026-05-11\thigh\tprevented-under-conditions\tnext.resume,next.no-vendor\t-\tsummary\tflaw\n";
	check_inventory(
		coverage,
		"podup-ingress 1\ndeny next.resume header=next-resume\n",
		"podup-ingress 1\ndeny next.no-vendor segment=vendor\n",
		1,
	);
}
