//! The severity every finding carries: the registry owns it, the check
//! function does not, and the two output surfaces print the same word.

use super::*;
use crate::audit::checks::CHECK_REGISTRY;

/// One service that fails a check of every severity: `privileged` is
/// critical, `no_cap_drop_all` is high, `writable_root` is medium and
/// `no_restart_policy` is low. The findings one service raises therefore
/// cover the whole scale, and the table's rollup has something to roll up.
const MIXED_COMPOSE: &str = "\
services:
  web:
    image: alpine
    privileged: true
";

/// Every finding the audit produces carries the severity the registry holds
/// for the check that raised it. The check function knows nothing about the
/// severity: `run_checks` copies it onto the finding, so a finding that
/// arrives with another severity is a registry and a report that disagree.
#[test]
fn every_finding_carries_the_severity_of_its_check() {
	let report = report_for_file(MIXED_COMPOSE);
	assert!(
		!report.findings.is_empty(),
		"the fixture must raise findings"
	);
	for finding in &report.findings {
		let registry = CHECK_REGISTRY
			.iter()
			.find(|c| c.id == finding.check)
			.unwrap_or_else(|| panic!("the registry does not name `{}`", finding.check));
		assert_eq!(
			finding.severity, registry.severity,
			"the finding for `{}` carries the wrong severity",
			finding.check
		);
	}
}

/// The findings of one service cover the whole scale, so the severity is
/// not one constant the registry hands to every check.
#[test]
fn one_service_raises_findings_of_every_severity() {
	let report = report_for_file(MIXED_COMPOSE);
	let mut seen: Vec<&str> = report
		.findings
		.iter()
		.map(|f| f.severity.as_str())
		.collect();
	seen.sort_unstable();
	seen.dedup();
	assert_eq!(
		seen,
		vec!["critical", "high", "low", "medium"],
		"the fixture must raise one finding of every severity: {seen:?}"
	);
}

/// `--format json` gives every finding a `severity` field: the lowercase
/// word the registry holds for the check that raised it.
#[test]
fn findings_json_carries_the_severity_of_each_finding() {
	let report = report_for_file(MIXED_COMPOSE);
	let mut buf: Vec<u8> = Vec::new();
	render_json_to(&mut buf, &report).expect("render");
	let stdout = String::from_utf8_lossy(&buf);
	let v: serde_json::Value = serde_json::from_str(&stdout).expect("JSON parses");
	let arr = v
		.get("findings")
		.and_then(|f| f.as_array())
		.expect("`findings` array");
	assert!(!arr.is_empty(), "the fixture must raise findings");
	for entry in arr {
		let check = entry
			.get("check")
			.and_then(|s| s.as_str())
			.unwrap_or_else(|| panic!("missing `check` field: {entry:?}"));
		let severity = entry
			.get("severity")
			.and_then(|s| s.as_str())
			.unwrap_or_else(|| panic!("missing `severity` field on `{check}`: {entry:?}"));
		let registry = CHECK_REGISTRY
			.iter()
			.find(|c| c.id == check)
			.unwrap_or_else(|| panic!("the registry does not name `{check}`"));
		assert_eq!(
			severity,
			registry.severity.as_str(),
			"the `severity` of `{check}` must mirror the registry"
		);
	}
}

/// The audit table carries a `SEVERITY` column between the service and the
/// findings, holding the worst severity among that service's findings. The
/// service column keeps its place: the severity never comes before it.
#[test]
fn findings_table_shows_the_worst_severity_of_each_service() {
	let file = parse_str(MIXED_COMPOSE).expect("compose parses");
	let report = audit_file(&file, &[]);
	let containers = audited_containers(&file);
	let mut buf: Vec<u8> = Vec::new();
	render_table_to(&mut buf, &containers, &report).expect("render");
	let out = String::from_utf8_lossy(&buf);
	let header = out.lines().next().unwrap_or_default();
	assert!(
		header.contains("SERVICE"),
		"the header names the service: {header:?}"
	);
	assert!(
		header.contains("SEVERITY"),
		"the header names the severity: {header:?}"
	);
	let service = header.find("SERVICE").expect("the SERVICE column");
	let severity = header.find("SEVERITY").expect("the SEVERITY column");
	let findings = header.find("FINDINGS").expect("the FINDINGS column");
	assert!(
		service < severity && severity < findings,
		"the columns read SERVICE, SEVERITY, FINDINGS: {header:?}"
	);
	// `web` is privileged, so the worst severity among its findings is the
	// critical one the registry gives `privileged`.
	let web_row = out
		.lines()
		.find(|l| l.starts_with("web"))
		.unwrap_or_else(|| panic!("the web row is missing from the table:\n{out}"));
	assert!(
		web_row.contains("critical"),
		"the web row names the worst severity among its findings: {web_row:?}"
	);
}

// ---------------------------------------------------------------------------
// The order of the scale
// ---------------------------------------------------------------------------

/// Every pair of the severity scale, the lowest level of the pair
/// first. The six pairs are the whole order: the gate compares a
/// finding's severity against a threshold, so this order is what
/// decides which findings a `--fail-on` level lets through.
const SEVERITY_PAIRS: [(audit::Severity, audit::Severity); 6] = [
	(audit::Severity::Low, audit::Severity::Medium),
	(audit::Severity::Low, audit::Severity::High),
	(audit::Severity::Low, audit::Severity::Critical),
	(audit::Severity::Medium, audit::Severity::High),
	(audit::Severity::Medium, audit::Severity::Critical),
	(audit::Severity::High, audit::Severity::Critical),
];

/// The severity scale is ordered from lowest to highest. Every pair is
/// asserted, not only the neighbouring ones, so two levels that compare
/// equal fail here.
#[test]
fn severity_orders_from_low_to_critical() {
	for (lower, higher) in SEVERITY_PAIRS {
		assert!(
			lower < higher,
			"`{}` must rank below `{}`",
			lower.as_str(),
			higher.as_str()
		);
	}
}

// ---------------------------------------------------------------------------
// The table
// ---------------------------------------------------------------------------

/// The body of a hardened service: every always-on check passes on it.
/// The `restart` line is missing on purpose, so a service built from
/// this block raises exactly one finding, `no_restart_policy`, low.
const HARDENED_BODY: &str = r#"    image: nginx:1.27@sha256:0e7bb5afc7e5e22ee46c4f2cd4a8b3fa63ad3f5d5e5e5e5e5e5e5e5e5e5e5e5e5e
    read_only: true
    cap_drop: [ALL]
    security_opt: [no-new-privileges:true]
    pids_limit: 200
    mem_limit: 512m
    memswap_limit: 512m
    init: true
    cpus: "1"
    healthcheck:
      test: ["CMD", "true"]
      x-podman-on-failure: restart
    userns_mode: auto
    environment:
      - LOG_LEVEL=info
"#;

/// The line that makes a hardened service clean.
const RESTART_LINE: &str = "    restart: unless-stopped\n";

/// The one line that turns a hardened service into a critical finding.
const PRIVILEGED_LINE: &str = "    privileged: true\n";

/// One hardened service named `name`. The two lines handed in are the
/// ones that change what the service raises: without the restart line
/// the service keeps one low finding, and `privileged` adds the one
/// critical finding.
fn hardened_service(name: &str, restart_line: &str, privileged_line: &str) -> String {
	format!("  {name}:\n{HARDENED_BODY}{restart_line}{privileged_line}")
}

/// The lines of the rendered table, without the detail lines under it.
/// The detail lines are indented two spaces; the header and the rows are
/// not.
fn table_rows(rendered: &str) -> Vec<&str> {
	rendered
		.lines()
		.filter(|line| !line.starts_with(' '))
		.collect()
}

/// The cells of the table row that belongs to `service`: the severity and
/// the findings, in that order. The service name is the first word of the
/// row and is not returned.
fn row_of<'a>(rows: &[&'a str], service: &str) -> Option<Vec<&'a str>> {
	rows.iter().skip(1).find_map(|row| {
		let mut words = row.split_whitespace();
		match words.next() {
			Some(first) if first == service => Some(words.collect()),
			_ => None,
		}
	})
}

/// The table gives every service its own row: the severity column holds
/// the worst severity among that service's findings, and a service with
/// no findings shows a dash in both columns.
#[test]
fn audit_table_gives_each_service_its_own_severity_row() {
	let yaml = format!(
		"services:\n{}{}{}",
		hardened_service("low", "", ""),
		hardened_service("critical", RESTART_LINE, PRIVILEGED_LINE),
		hardened_service("clean", RESTART_LINE, "")
	);
	let file = parse_str(&yaml).expect("compose parses");
	let report = audit_file(&file, &[]);
	let containers = audited_containers(&file);
	let mut buf: Vec<u8> = Vec::new();
	render_table_to(&mut buf, &containers, &report).expect("render");
	let out = String::from_utf8_lossy(&buf);
	let rows = table_rows(&out);
	assert_eq!(
		row_of(&rows, "low"),
		Some(vec!["low", "no_restart_policy"]),
		"the low row carries its own severity and its check id:\n{out}"
	);
	assert_eq!(
		row_of(&rows, "critical"),
		Some(vec!["critical", "privileged"]),
		"the critical row carries its own severity and its check id:\n{out}"
	);
	assert_eq!(
		row_of(&rows, "clean"),
		Some(vec!["-", "-"]),
		"a service with no findings shows a dash in both columns:\n{out}"
	);
}
