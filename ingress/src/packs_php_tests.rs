//! The PHP pack, its optional file and its coverage inventory, read through `include_str!` and held to the same checks as
//! the Next.js pack.

use super::framework_checks::{
	check_except, check_inventory, check_near, check_optional, compose_pack, written_ids,
};

/// The rules of the PHP pack, the optional file and the coverage inventory, as the program reads them.
const PHP_RULES: &str = include_str!("../packs/php/1.0.0/rules.policy");
const OPTIONAL: &str = include_str!("../packs/php/1.0.0/optional.policy");
const COVERAGE: &str = include_str!("../packs/php/1.0.0/coverage.tsv");

/// The rules, the optional file and the coverage inventory of the PHP pack version 1.1.0.
const RULES_110: &str = include_str!("../packs/php/1.1.0/rules.policy");
const OPTIONAL_110: &str = include_str!("../packs/php/1.1.0/optional.policy");
const COVERAGE_110: &str = include_str!("../packs/php/1.1.0/coverage.tsv");

#[test]
fn the_php_pack_composes_on_the_baseline_and_every_id_starts_with_php() {
	let policy = compose_pack("php", "php.", PHP_RULES);
	let denies: Vec<&str> = policy.denies.iter().map(|rule| rule.id.as_str()).collect();
	assert_eq!(
		denies.len(),
		20,
		"the seventeen baseline rules and three of the pack"
	);
	assert_eq!(
		denies[17..],
		["php.manifests", "php.server-config", "php.upload-script"]
	);
	let scripts: Vec<&str> = policy.scripts.iter().map(|rule| rule.id.as_str()).collect();
	assert_eq!(scripts, ["php.entry"]);
	assert_eq!(policy.scripts[0].paths, ["/index.php"]);
	assert_eq!(policy.strips.len(), 1, "the pack strips no header");
	assert_eq!(written_ids(PHP_RULES).len(), 4);
}

#[test]
fn an_excepted_rule_of_the_php_pack_leaves_the_policy_and_is_listed() {
	check_except("php", PHP_RULES);
}

#[test]
fn near_names_and_versions_of_the_php_pack_find_nothing() {
	check_near("php", "1.0.0");
}

#[test]
fn the_optional_file_composes_as_an_operators_file_with_both_packs() {
	check_optional("php", "php.", PHP_RULES, OPTIONAL, 3);
}

#[test]
fn the_coverage_inventory_lists_11_classes_each_once_and_names_known_rules() {
	check_inventory(COVERAGE, PHP_RULES, OPTIONAL, 11);
}

#[test]
fn the_php_pack_1_1_0_adds_the_script_name_rule_to_the_rules_of_1_0_0() {
	let policy = compose_pack("php", "php.", RULES_110);
	let denies: Vec<&str> = policy.denies.iter().map(|rule| rule.id.as_str()).collect();
	assert_eq!(
		denies.len(),
		21,
		"the seventeen baseline rules and four of the pack"
	);
	assert_eq!(
		denies[17..],
		[
			"php.manifests",
			"php.server-config",
			"php.upload-script",
			"php.upload-script-name"
		]
	);
	assert_eq!(written_ids(RULES_110).len(), 5);
}

#[test]
fn an_excepted_rule_of_the_php_pack_1_1_0_leaves_the_policy_and_is_listed() {
	check_except("php", RULES_110);
}

#[test]
fn near_names_and_versions_of_the_php_pack_1_1_0_find_nothing() {
	check_near("php", "1.1.0");
}

#[test]
fn the_optional_file_of_1_1_0_composes_as_an_operators_file_with_both_packs() {
	check_optional("php", "php.", RULES_110, OPTIONAL_110, 3);
}

#[test]
fn the_coverage_inventory_of_1_1_0_lists_11_classes_each_once_and_names_known_rules() {
	check_inventory(COVERAGE_110, RULES_110, OPTIONAL_110, 11);
}
