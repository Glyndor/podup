use podup::parse_str;

use super::{check_custom_dns, check_sysctl_override, check_ulimit_unbounded};
use crate::audit::Finding;

fn run(
	yaml: &str,
	check: fn(
		&str,
		&podup::compose::types::Service,
		&podup::compose::types::ComposeFile,
	) -> Vec<Finding>,
) -> Vec<Finding> {
	let file = parse_str(yaml).expect("compose parses");
	let (name, service) = file.services.first().expect("service exists");
	check(name, service, &file)
}

fn service(body: &str) -> String {
	format!("services:\n  web:\n    image: alpine\n{body}")
}

#[test]
fn custom_dns_reports_nonempty_forms_and_is_silent_when_absent_or_empty() {
	for body in [
		"    dns: 1.1.1.1\n",
		"    dns: [1.1.1.1]\n",
		"    dns_search: [example.org]\n    dns_opt: ndots:2\n",
	] {
		assert_eq!(run(&service(body), check_custom_dns).len(), 1);
	}
	for body in [
		"",
		"    dns: []\n",
		"    dns: ''\n",
		"    dns_search: []\n    dns_opt: ''\n",
	] {
		assert!(run(&service(body), check_custom_dns).is_empty(), "{body}");
	}
}

#[test]
fn sysctl_reports_map_and_list_and_is_silent_when_absent_or_empty() {
	for body in [
		"    sysctls:\n      net.core.somaxconn: 1024\n",
		"    sysctls: [net.core.somaxconn=1024]\n",
	] {
		let findings = run(&service(body), check_sysctl_override);
		assert_eq!(findings.len(), 1);
		assert_eq!(
			findings[0].reason,
			"sysctl net.core.somaxconn=1024 is set: reported, not assessed"
		);
	}
	for body in ["", "    sysctls: []\n", "    sysctls: {}\n"] {
		assert!(
			run(&service(body), check_sysctl_override).is_empty(),
			"{body}"
		);
	}
}

#[test]
fn ulimit_reports_unlimited_soft_hard_and_both_but_not_finite_values() {
	for (value, expected) in [
		("-1", "ulimit nofile is unlimited (soft, hard)"),
		("{soft: -1, hard: 10}", "ulimit nofile is unlimited (soft)"),
		("{soft: 10, hard: -1}", "ulimit nofile is unlimited (hard)"),
		(
			"{soft: -1, hard: -2}",
			"ulimit nofile is unlimited (soft, hard)",
		),
	] {
		let findings = run(
			&service(&format!("    ulimits:\n      nofile: {value}\n")),
			check_ulimit_unbounded,
		);
		assert_eq!(findings.len(), 1);
		assert_eq!(findings[0].reason, expected);
	}
	for value in ["0", "100", "{soft: 0, hard: 100}"] {
		assert!(run(
			&service(&format!("    ulimits:\n      nofile: {value}\n")),
			check_ulimit_unbounded
		)
		.is_empty());
	}
	assert!(run(&service(""), check_ulimit_unbounded).is_empty());
}

#[test]
fn sysctl_findings_come_out_in_name_order_whatever_the_file_order() {
	let findings = run(
		&service(
			"    sysctls:\n      net.ipv4.ip_forward: \"1\"\n      net.core.somaxconn: 1024\n",
		),
		check_sysctl_override,
	);
	assert_eq!(findings.len(), 2, "{findings:?}");
	assert!(
		findings[0].reason.contains("net.core.somaxconn"),
		"{findings:?}"
	);
	assert!(
		findings[1].reason.contains("net.ipv4.ip_forward"),
		"{findings:?}"
	);
}

#[test]
fn custom_dns_names_every_key_it_finds() {
	let findings = run(
		&service("    dns: [1.1.1.1]\n    dns_search: [example.org]\n"),
		check_custom_dns,
	);
	assert_eq!(findings.len(), 1, "{findings:?}");
	assert!(
		findings[0].reason.contains("dns, dns_search"),
		"{findings:?}"
	);
}
