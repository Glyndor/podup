//! The cases of the shared checks that the first part does not cover (see `framework_checks`): the calendar of a date, the
//! shape and the sets of an inventory row, a rule out of its prefix, the lines an optional file may carry, and a comment.

use super::framework_checks::{
	check_inventory, check_optional, compose_pack, is_date, written_ids,
};

/// The text of a panic, as a test reads it.
fn panic_text(payload: Box<dyn std::any::Any + Send>) -> String {
	payload
		.downcast_ref::<String>()
		.cloned()
		.or_else(|| payload.downcast_ref::<&str>().map(|text| text.to_string()))
		.unwrap_or_default()
}

#[test]
fn a_leap_year_is_judged_by_the_calendar() {
	for (text, real) in [
		("2000-02-29", true),
		("2028-02-29", true),
		("2100-02-29", false),
		("2026-02-29", false),
		("1900-02-29", false),
	] {
		assert_eq!(is_date(text), real, "{text}");
	}
}

#[test]
fn an_inventory_row_outside_its_sets_or_its_shape_is_refused() {
	let cases = [
		// seven fields instead of eight
		(
			"-\t-\t-\tunsupported\t-\tcondition\tflaw\n",
			"left == right",
		),
		// no advisory id, yet a date
		(
			"-\t2026-05-11\t-\tunsupported\t-\t-\tcondition\tflaw\n",
			"a row without an advisory id has no date or severity",
		),
		// a severity outside its set
		(
			"GHSA-c4j6-fc7j-m34r\t2026-05-11\tinfo\tunsupported\t-\t-\tcondition\tflaw\n",
			"has the severity info",
		),
		// a class outside its set
		(
			"GHSA-c4j6-fc7j-m34r\t2026-05-11\thigh\tprevent\t-\t-\tcondition\tflaw\n",
			"has the class prevent",
		),
		(
			"-\t-\t-\tfixed\t-\t-\tcondition\tflaw\n",
			"has the class fixed",
		),
		// a condition made of one blank
		(
			"GHSA-c4j6-fc7j-m34r\t2026-05-11\thigh\tmitigated\tnext.a\t-\t \tflaw\n",
			"states no condition",
		),
	];
	for (coverage, message) in cases {
		let outcome = std::panic::catch_unwind(|| {
			check_inventory(coverage, "podup-ingress 1\n", "podup-ingress 1\n", 1)
		});
		let text = match outcome {
			Ok(()) => String::from("no panic"),
			Err(payload) => panic_text(payload),
		};
		assert!(text.contains(message), "{coverage:?} gave: {text}");
	}
}

#[test]
#[should_panic(expected = "[\"nextx.a\"]")]
fn a_pack_rule_out_of_its_prefix_is_refused() {
	compose_pack("next", "next.", "podup-ingress 1\ndeny nextx.a header=x\n");
}

#[test]
fn an_optional_file_with_strip_and_script_lines_is_held_by_the_policy() {
	check_optional(
		"next",
		"next.",
		"podup-ingress 1\n",
		"podup-ingress 1\nlisten 8080\nupstream app 3000\npublic-host www.example.com\nstrip next.x-strip x-a\nscript next.y-script .php /i.php\n",
		2,
	);
}

/// The rules of the PHP pack, as the program reads them.
const PHP_RULES: &str = include_str!("../packs/php/1.0.0/rules.policy");

#[test]
#[should_panic(expected = "the optional file excepts a rule")]
fn an_optional_file_that_excepts_a_baseline_rule_is_refused() {
	check_optional(
		"php",
		"php.",
		PHP_RULES,
		"podup-ingress 1\nlisten 8080\nupstream app 3000\npublic-host www.example.com\nexcept base.dot-segment the app needs it\n",
		0,
	);
}

#[test]
#[should_panic(expected = "the optional file excepts a rule")]
fn an_optional_file_that_excepts_a_rule_of_the_pack_is_refused() {
	check_optional(
		"php",
		"php.",
		PHP_RULES,
		"podup-ingress 1\nlisten 8080\nupstream app 3000\npublic-host www.example.com\nexcept php.entry the app needs it\n",
		0,
	);
}

#[test]
fn a_commented_rule_is_not_counted() {
	assert_eq!(
		written_ids("podup-ingress 1\n# deny next.old header=x\n"),
		Vec::<&str>::new()
	);
}

#[test]
#[should_panic(expected = "names a rule the pack does not hold")]
fn a_prevention_by_an_optional_rule_with_configuration_dash_is_refused() {
	let coverage = "GHSA-c4j6-fc7j-m34r\t2026-05-11\thigh\tprevented-under-conditions\tnext.no-upgrade\t-\tRefuse WebSocket upgrades if the app does not need them.\thas upgrades\n";
	check_inventory(
		coverage,
		"podup-ingress 1\n",
		"podup-ingress 1\ndeny next.no-upgrade upgrade\n",
		1,
	);
}

#[test]
fn written_ids_reads_the_allow_method_lines_too() {
	let rules = "podup-ingress 1\ndeny next.a header=x\nstrip next.b x-a\nscript next.c .php /i.php\nallow-method next.only-get GET\n";
	assert_eq!(
		written_ids(rules),
		["next.a", "next.b", "next.c", "next.only-get"]
	);
}
