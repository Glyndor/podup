//! The Next.js pack, its optional file and its coverage inventory, read through `include_str!` and held to the rules of
//! the composition and to the inventory's own shape.

use super::framework_checks::{
	check_except, check_inventory, check_near, check_optional, compose_pack, written_ids,
};

/// The rules of the Next.js pack, the optional file and the coverage inventory, as the program reads them.
const NEXT_RULES: &str = include_str!("../packs/nextjs/1.0.0/rules.policy");
const OPTIONAL: &str = include_str!("../packs/nextjs/1.0.0/optional.policy");
const COVERAGE: &str = include_str!("../packs/nextjs/1.0.0/coverage.tsv");

#[test]
fn the_nextjs_pack_composes_on_the_baseline_and_every_id_starts_with_next() {
	let policy = compose_pack("nextjs", "next.", NEXT_RULES);
	let denies: Vec<&str> = policy.denies.iter().map(|rule| rule.id.as_str()).collect();
	assert_eq!(
		denies.len(),
		14,
		"the twelve baseline rules and two of the pack"
	);
	assert_eq!(denies[12..], ["next.middleware-subrequest", "next.resume"]);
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
	check_optional("nextjs", "next.", NEXT_RULES, OPTIONAL, 7);
}

#[test]
fn the_coverage_inventory_lists_84_advisories_each_once_and_names_known_rules() {
	check_inventory(COVERAGE, NEXT_RULES, OPTIONAL, 84);
}
