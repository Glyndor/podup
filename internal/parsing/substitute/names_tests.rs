use std::collections::HashMap;

use super::{get, put};

fn map(pairs: &[(&str, &str)]) -> HashMap<String, String> {
	pairs
		.iter()
		.map(|(k, v)| (k.to_string(), v.to_string()))
		.collect()
}

#[test]
fn an_exact_name_is_found_with_or_without_case_rules() {
	let vars = map(&[("PATH", "exact")]);
	assert_eq!(get(&vars, "PATH", false).map(String::as_str), Some("exact"));
	assert_eq!(get(&vars, "PATH", true).map(String::as_str), Some("exact"));
}

#[test]
fn a_name_in_another_case_is_found_only_when_case_is_ignored() {
	let vars = map(&[("Path", "from-process")]);
	assert_eq!(get(&vars, "PATH", false), None);
	assert_eq!(get(&vars, "path", false), None);
	assert_eq!(
		get(&vars, "PATH", true).map(String::as_str),
		Some("from-process")
	);
	assert_eq!(
		get(&vars, "path", true).map(String::as_str),
		Some("from-process")
	);
}

#[test]
fn a_missing_name_is_missing_either_way() {
	let vars = map(&[("Path", "x")]);
	assert_eq!(get(&vars, "HOME", true), None);
	assert_eq!(get(&vars, "HOME", false), None);
}

#[test]
fn an_exact_match_beats_a_case_variant_when_both_exist() {
	let vars = map(&[("Path", "other"), ("PATH", "exact")]);
	assert_eq!(get(&vars, "PATH", true).map(String::as_str), Some("exact"));
}

#[test]
fn put_with_case_rules_replaces_the_variant_and_keeps_the_new_spelling() {
	let mut vars = map(&[("Path", "from-dotenv"), ("HOME", "h")]);
	put(&mut vars, "PATH", "from-later".to_string(), true);
	assert_eq!(vars.len(), 2);
	assert_eq!(vars.get("PATH").map(String::as_str), Some("from-later"));
	assert!(!vars.contains_key("Path"));
}

#[test]
fn put_without_case_rules_keeps_both_spellings() {
	let mut vars = map(&[("Path", "a")]);
	put(&mut vars, "PATH", "b".to_string(), false);
	assert_eq!(vars.len(), 2);
	assert_eq!(vars.get("Path").map(String::as_str), Some("a"));
	assert_eq!(vars.get("PATH").map(String::as_str), Some("b"));
}

#[test]
fn put_of_the_same_spelling_replaces_it_either_way() {
	for ignore_case in [false, true] {
		let mut vars = map(&[("MYVAR", "one")]);
		put(&mut vars, "MYVAR", "two".to_string(), ignore_case);
		assert_eq!(vars.len(), 1);
		assert_eq!(vars.get("MYVAR").map(String::as_str), Some("two"));
	}
}

#[test]
fn a_later_put_wins_over_an_earlier_one_in_another_case() {
	let mut vars = HashMap::new();
	put(&mut vars, "MyVar", "first".to_string(), true);
	put(&mut vars, "MYVAR", "last".to_string(), true);
	assert_eq!(vars.len(), 1);
	assert_eq!(get(&vars, "myvar", true).map(String::as_str), Some("last"));
	assert_eq!(vars.get("MYVAR").map(String::as_str), Some("last"));
}

/// A process variable `MyVar` is read under every spelling of the Windows rule,
/// and not under another spelling when the rule is off.
#[test]
fn a_process_name_is_read_in_any_case_only_under_the_windows_rule() {
	let vars = map(&[("MyVar", "process")]);
	for spelling in ["MYVAR", "myvar", "MyVar"] {
		assert_eq!(
			get(&vars, spelling, true).map(String::as_str),
			Some("process"),
			"{spelling}"
		);
	}
	// Off the rule only the exact spelling matches.
	assert_eq!(
		get(&vars, "MyVar", false).map(String::as_str),
		Some("process")
	);
	assert_eq!(get(&vars, "MYVAR", false), None);
	assert_eq!(get(&vars, "myvar", false), None);
}
