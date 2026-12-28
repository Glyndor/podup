//! The Next.js pack, its optional file, its advisory snapshot and its coverage inventory, read through `include_str!` and
//! held to the rules of the composition and to the inventory's own shape.

use std::collections::BTreeSet;

use super::framework_checks::{
	check_except, check_inventory, check_near, check_optional, compose_pack, is_date, written_ids,
};

/// The rules of the Next.js pack, the optional file, the coverage inventory and the dated advisory snapshot.
const NEXT_RULES: &str = include_str!("../packs/nextjs/1.0.0/rules.policy");
const OPTIONAL: &str = include_str!("../packs/nextjs/1.0.0/optional.policy");
const COVERAGE: &str = include_str!("../packs/nextjs/1.0.0/coverage.tsv");
const SNAPSHOT: &str = include_str!("../packs/nextjs/1.0.0/advisories-2026-12-27.txt");

/// The rows of the inventory, without its comment lines.
fn table_rows() -> Vec<&'static str> {
	COVERAGE
		.lines()
		.filter(|line| !line.starts_with('#'))
		.collect()
}

#[test]
fn the_nextjs_pack_composes_on_the_baseline_and_every_id_starts_with_next() {
	let policy = compose_pack("nextjs", "next.", NEXT_RULES);
	let denies: Vec<&str> = policy.denies.iter().map(|rule| rule.id.as_str()).collect();
	assert_eq!(
		denies.len(),
		19,
		"the seventeen baseline rules and two of the pack"
	);
	assert_eq!(denies[17..], ["next.middleware-subrequest", "next.resume"]);
	assert_eq!(policy.strips[1].id, "next.inbound-csp");
	assert_eq!(
		policy.strips[1].headers,
		[
			"content-security-policy",
			"content-security-policy-report-only"
		]
	);
	assert_eq!(written_ids(NEXT_RULES).len(), 3);
}

#[test]
fn an_excepted_rule_of_the_nextjs_pack_leaves_the_policy_and_is_listed() {
	check_except("nextjs", NEXT_RULES);
}

#[test]
fn near_names_and_versions_of_the_nextjs_pack_find_nothing() {
	check_near("nextjs", "1.0.0");
}

#[test]
fn the_optional_file_composes_as_an_operators_file_with_both_packs() {
	check_optional("nextjs", "next.", NEXT_RULES, OPTIONAL, 9);
}

#[test]
fn the_advisory_snapshot_is_dated_and_its_ids_are_the_advisory_rows_of_the_inventory() {
	let mut lines = SNAPSHOT.lines();
	assert!(lines
		.next()
		.is_some_and(|line| line.starts_with("# Snapshot of the npm advisories")));
	let date = lines
		.next()
		.and_then(|line| line.strip_prefix("# date "))
		.unwrap_or_default();
	assert!(is_date(date), "the snapshot has the date {date:?}");
	assert!(lines
		.next()
		.is_some_and(|line| line.starts_with("# source https://")));
	let snapshot: BTreeSet<&str> = lines.collect();
	let listed: BTreeSet<&str> = table_rows()
		.iter()
		.filter_map(|row| row.split('\t').next())
		.filter(|id| id.starts_with("GHSA-"))
		.collect();
	assert_eq!(listed, snapshot);
}

#[test]
fn the_coverage_inventory_lists_each_row_once_and_names_known_rules() {
	check_inventory(COVERAGE, NEXT_RULES, OPTIONAL, table_rows().len());
}

#[test]
fn every_row_of_the_nextjs_inventory_carries_the_proof_column() {
	let short: Vec<&str> = table_rows()
		.into_iter()
		.filter(|row| row.split('\t').count() != 9)
		.collect();
	assert!(short.is_empty(), "rows without the proof column: {short:?}");
}
