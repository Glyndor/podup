//! The coverage inventory of the baseline pack: one row per advisory of issue 2767, each once, each naming rules of the pack
//! or a fixed behaviour of the filter, each proved by a test that sends the request form. The health-check allowance that
//! the documentation shows is held to the same policy language.

use crate::packs::{find, DEFAULT_BASELINE};
use crate::policy::{Policy, Source, SourceKind};
use crate::request::head::parse;
use crate::request::judge::judge;

/// The rules of the baseline pack and its coverage inventory, as the program reads them.
const RULES: &str = include_str!("../packs/baseline/1.0.0/rules.policy");
const COVERAGE: &str = include_str!("../packs/baseline/1.0.0/coverage.tsv");

/// The advisories that issue 2767 names, in full.
const ISSUE: [&str; 6] = [
	"GHSA-2pvr-wf23-7pc7",
	"GHSA-qh8j-hqjv-7m4x",
	"GHSA-569q-mpph-wgww",
	"GHSA-x732-6j76-qmhm",
	"GHSA-49w6-73cw-chjr",
	"GHSA-f59h-q822-g45g",
];

/// The statuses a row may have. A row is `prevented` only when a test sends its request form.
const STATUSES: [&str; 3] = ["prevented", "mitigated", "unsupported"];

/// The columns of a row: the advisory, its publication, severity, status, rules, configuration, condition, class of
/// problem and the test that proves it.
const COLUMNS: usize = 9;

/// The rows of the inventory, without the comment lines.
fn rows() -> Vec<Vec<&'static str>> {
	COVERAGE
		.lines()
		.filter(|line| !line.starts_with('#') && !line.is_empty())
		.map(|line| line.split('\t').collect())
		.collect()
}

/// The source of a test file the inventory names, as the crate reads it.
fn test_source(path: &str) -> Option<&'static str> {
	match path {
		"tests/wire.rs" => Some(include_str!("../tests/wire.rs")),
		"tests/pack_baseline.rs" => Some(include_str!("../tests/pack_baseline.rs")),
		"tests/forwarding.rs" => Some(include_str!("../tests/forwarding.rs")),
		"src/request/head_tests.rs" => Some(include_str!("request/head_tests.rs")),
		_ => None,
	}
}

/// True when the rules of the pack name the id as their second word.
fn rule_is_written(id: &str) -> bool {
	RULES
		.lines()
		.any(|line| line.split_ascii_whitespace().nth(1) == Some(id))
}

#[test]
fn the_inventory_has_one_row_for_each_advisory_of_the_issue_and_no_other() {
	let rows = rows();
	let mut ids: Vec<&str> = rows.iter().map(|row| row[0]).collect();
	ids.sort_unstable();
	let mut want = ISSUE.to_vec();
	want.sort_unstable();
	assert_eq!(ids, want, "each advisory of the issue, once");
}

#[test]
fn every_row_has_all_its_columns_and_a_known_status() {
	for row in rows() {
		assert_eq!(row.len(), COLUMNS, "{row:?}");
		assert!(STATUSES.contains(&row[3]), "{row:?}");
	}
}

#[test]
fn every_rule_a_row_names_exists_in_the_pack_or_is_a_fixed_behaviour() {
	for row in rows() {
		if row[4] == "-" {
			assert!(
				row[3] == "unsupported",
				"only an unsupported row names no rule: {row:?}"
			);
			continue;
		}
		for rule in row[4].split(',') {
			if let Some(name) = rule.strip_prefix("setting:") {
				assert!(!name.is_empty(), "{row:?}");
			} else {
				assert!(
					rule_is_written(rule),
					"{rule} is not a rule of the pack: {row:?}"
				);
			}
		}
	}
}

#[test]
fn an_unsupported_row_names_no_rule_and_a_proved_row_names_its_test() {
	for row in rows() {
		if row[3] == "unsupported" {
			assert_eq!(row[4], "-", "{row:?}");
			assert_eq!(row[8], "-", "{row:?}");
		} else {
			assert_ne!(
				row[8], "-",
				"a row that is not unsupported names its test: {row:?}"
			);
		}
	}
}

#[test]
fn every_test_a_row_names_is_a_function_of_the_file_it_names() {
	for row in rows() {
		if row[8] == "-" {
			continue;
		}
		let (path, function) = row[8]
			.split_once("::")
			.unwrap_or_else(|| panic!("file::function: {row:?}"));
		let source =
			test_source(path).unwrap_or_else(|| panic!("a file the inventory reads: {row:?}"));
		assert!(
			source.contains(&format!("fn {function}(")),
			"{function} is not in {path}: {row:?}"
		);
	}
}

/// The lines of the health-check allowance the documentation shows: the public host of the application and the address
/// of the monitor. The port is not part of a public host: a Host with any port names the address.
const HEALTH: &str = "public-host app.example.com\npublic-host 203.0.113.7\n";

/// The policy of the baseline with the operator's lines, composed as the program composes them.
fn composed(operator: &str) -> Policy {
	let baseline = find("baseline", DEFAULT_BASELINE).expect("the baseline is shipped");
	let generated = "podup-ingress 1\nlisten 8080\nupstream app 3000\n";
	let operator = format!("podup-ingress 1\n{operator}");
	let sources = [
		Source {
			name: "generated",
			text: generated,
			kind: SourceKind::Generated,
		},
		Source {
			name: "baseline",
			text: baseline.rules,
			kind: SourceKind::Pack,
		},
		Source {
			name: "policy",
			text: &operator,
			kind: SourceKind::User,
		},
	];
	Policy::compose(&sources).expect("the policy composes")
}

/// The status and rule a request with this Host gets from the policy.
fn judged(policy: &Policy, host: &str) -> (u16, String) {
	let bytes = format!("GET /healthz HTTP/1.1\r\nHost: {host}\r\n\r\n");
	let head = parse(bytes.as_bytes(), Some(16_384), Some(100))
		.expect("the head parses")
		.expect("the head is complete");
	match judge(policy, &head) {
		Ok(_) => (200, String::new()),
		Err(refusal) => (refusal.status, refusal.rule),
	}
}

#[test]
fn the_health_check_allowance_passes_the_monitor_by_address_and_refuses_other_addresses() {
	let policy = composed(HEALTH);
	assert_eq!(judged(&policy, "203.0.113.7:8080"), (200, String::new()));
	assert_eq!(judged(&policy, "203.0.113.7"), (200, String::new()));
	assert_eq!(judged(&policy, "app.example.com"), (200, String::new()));
	assert_eq!(
		judged(&policy, "203.0.113.8:8080"),
		(421, "host.unlisted".to_string())
	);
}

#[test]
fn without_the_allowance_the_monitor_by_address_is_refused() {
	let policy = composed("public-host app.example.com\n");
	assert_eq!(
		judged(&policy, "203.0.113.7:8080"),
		(421, "host.unlisted".to_string())
	);
}
