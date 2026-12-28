//! Coverage for the three network opt-in checks: `default_network`,
//! `network_not_internal` and `external_network_unknown`. Each test enables
//! the three flags, because the checks are silent without them.

use podup::compose::types::ComposeFile;
use podup::parse_str;

use crate::audit::{audit_file, Finding};

/// The flags that enable the three network checks.
const NETWORK_OPT_IN: &[&str] = &[
	"--default-network",
	"--network-not-internal",
	"--external-network-unknown",
];

/// Run every check with the network flags on and return the findings.
fn report_for(yaml: &str) -> Vec<Finding> {
	let file = parse_str(yaml).expect("compose parses");
	audit_file(&file, NETWORK_OPT_IN).findings
}

/// The findings of one check id, as `(service, reason)` pairs.
fn of_check<'a>(findings: &'a [Finding], check: &str) -> Vec<(&'a str, &'a str)> {
	findings
		.iter()
		.filter(|f| f.check == check)
		.map(|f| (f.service.as_str(), f.reason.as_str()))
		.collect()
}

#[test]
fn default_network_fires_when_no_network_is_named() {
	let findings = report_for("services:\n  web:\n    image: nginx\n");
	assert_eq!(
		of_check(&findings, "default_network").len(),
		1,
		"a missing `networks:` joins the default network: {findings:#?}"
	);
}

#[test]
fn default_network_fires_for_empty_and_explicit_default_attachments() {
	for body in ["networks: []", "networks: {}", "networks: [default]"] {
		let yaml = format!("services:\n  web:\n    image: nginx\n    {body}\n");
		let findings = report_for(&yaml);
		assert_eq!(
			of_check(&findings, "default_network").len(),
			1,
			"`{body}` must count as the default network: {findings:#?}"
		);
	}
}

#[test]
fn default_network_silent_for_a_named_non_default_network() {
	let yaml = "services:\n  web:\n    image: nginx\n    networks: [backend]\nnetworks:\n  backend:\n    internal: true\n";
	let findings = report_for(yaml);
	assert!(
		of_check(&findings, "default_network").is_empty(),
		"a named network is not the default: {findings:#?}"
	);
}

#[test]
fn network_not_internal_silent_when_the_network_is_internal() {
	let yaml = "services:\n  db:\n    image: postgres\n    networks: [backend]\nnetworks:\n  backend:\n    internal: true\n";
	let findings = report_for(yaml);
	assert!(
		of_check(&findings, "network_not_internal").is_empty(),
		"`internal: true` is silent: {findings:#?}"
	);
}

#[test]
fn network_not_internal_names_the_network_when_internal_is_absent_or_false() {
	for body in ["backend:\n", "backend:\n    internal: false\n"] {
		let yaml = format!(
			"services:\n  web:\n    image: nginx\n    networks: [backend]\nnetworks:\n  {body}"
		);
		let findings = report_for(&yaml);
		let hits = of_check(&findings, "network_not_internal");
		assert_eq!(hits.len(), 1, "one finding for `{body}`: {findings:#?}");
		assert!(
			hits[0].1.contains("`backend`"),
			"the finding must name the network: {}",
			hits[0].1
		);
	}
}

#[test]
fn network_not_internal_reports_only_the_non_internal_network_in_a_mixed_list() {
	let yaml = "services:\n  web:\n    image: nginx\n    networks: [backend, edge]\nnetworks:\n  backend:\n    internal: true\n  edge:\n    internal: false\n";
	let findings = report_for(yaml);
	let hits = of_check(&findings, "network_not_internal");
	assert_eq!(hits.len(), 1, "only `edge` is reported: {findings:#?}");
	assert!(hits[0].1.contains("`edge`"), "{}", hits[0].1);
	assert!(!hits[0].1.contains("`backend`"), "{}", hits[0].1);
}

#[test]
fn external_network_unknown_fires_for_an_external_network() {
	let yaml = "services:\n  web:\n    image: nginx\n    networks: [shared]\nnetworks:\n  shared:\n    external: true\n";
	let findings = report_for(yaml);
	let hits = of_check(&findings, "external_network_unknown");
	assert_eq!(hits.len(), 1, "one external finding: {findings:#?}");
	assert!(hits[0].1.contains("`shared`"), "{}", hits[0].1);
	assert!(
		of_check(&findings, "network_not_internal").is_empty(),
		"an external network is left to the external check: {findings:#?}"
	);
}

#[test]
fn network_mode_none_has_no_network_findings() {
	let yaml = "services:\n  web:\n    image: nginx\n    network_mode: none\n";
	let findings = report_for(yaml);
	for check in [
		"default_network",
		"network_not_internal",
		"external_network_unknown",
	] {
		assert!(
			of_check(&findings, check).is_empty(),
			"`network_mode: none` must not fire `{check}`: {findings:#?}"
		);
	}
}

#[test]
fn network_mode_other_than_none_or_shared_namespace_is_reported() {
	// The engine accepts these as namespace modes (with options split only for
	// pasta and slirp4netns), even when they are not a recognized standard mode.
	for mode in [
		"bridge",
		"default",
		"private",
		"slirp4netns",
		"pasta",
		"pasta:-T,15432",
		"slirp4netns:allow_host_loopback=true",
		"mystery",
		"",
	] {
		let yaml = format!("services:\n  web:\n    image: nginx\n    network_mode: \"{mode}\"\n");
		let findings = report_for(&yaml);
		let hits = of_check(&findings, "network_not_internal");
		assert_eq!(hits.len(), 1, "mode {mode:?}: {findings:#?}");
		assert!(hits[0].1.contains(mode), "mode {mode:?}: {}", hits[0].1);
		assert!(hits[0]
			.1
			.contains("gives the service a route the file does not mark as internal"));
	}
}

#[test]
fn network_mode_without_declaration_keeps_the_default_network_answer() {
	let findings = report_for("services:\n  web:\n    image: nginx\n");
	assert_eq!(of_check(&findings, "network_not_internal").len(), 1);
}

#[test]
fn network_mode_that_shares_a_namespace_has_no_network_findings() {
	// `network_mode` replaces the compose networks, so the three checks have
	// nothing to read. The service it points at stays on an internal network
	// of its own and raises nothing either.
	for mode in ["host", "service:db", "container:abc"] {
		let yaml = format!(
			"services:\n  db:\n    image: postgres\n    networks: [backend]\n  web:\n    image: nginx\n    network_mode: \"{mode}\"\nnetworks:\n  backend:\n    internal: true\n"
		);
		let findings = report_for(&yaml);
		for check in [
			"default_network",
			"network_not_internal",
			"external_network_unknown",
		] {
			assert!(
				of_check(&findings, check).is_empty(),
				"`network_mode: {mode}` must not fire `{check}`: {findings:#?}"
			);
		}
	}
}

#[test]
fn network_not_internal_names_the_default_network_when_none_is_declared() {
	// A service that names no network joins the default network, and the file
	// declares no network of its own.
	let findings = report_for("services:\n  web:\n    image: nginx\n");
	let hits = of_check(&findings, "network_not_internal");
	assert_eq!(
		hits.len(),
		1,
		"the default network is one finding: {findings:#?}"
	);
	assert!(
		hits[0].1.contains("`default`"),
		"the finding must name the network: {}",
		hits[0].1
	);
}

#[test]
fn network_checks_read_a_mixed_list_of_networks() {
	// `default` is named explicitly next to an internal network.
	let yaml = "services:\n  web:\n    image: nginx\n    networks: [default, backend]\nnetworks:\n  backend:\n    internal: true\n";
	let findings = report_for(yaml);
	assert_eq!(
		of_check(&findings, "default_network").len(),
		1,
		"the default network is named: {findings:#?}"
	);
	let hits = of_check(&findings, "network_not_internal");
	assert_eq!(
		hits.len(),
		1,
		"only the default network is not internal: {findings:#?}"
	);
	assert!(hits[0].1.contains("`default`"), "{}", hits[0].1);
	assert!(!hits[0].1.contains("`backend`"), "{}", hits[0].1);
}

#[test]
fn external_network_unknown_stays_silent_when_external_is_false() {
	// `external: false` is a network of this project, not one whose
	// definition lives outside the file.
	let yaml = "services:\n  web:\n    image: nginx\n    networks: [shared]\nnetworks:\n  shared:\n    external: false\n";
	let findings = report_for(yaml);
	assert!(
		of_check(&findings, "external_network_unknown").is_empty(),
		"`external: false` is not an external network: {findings:#?}"
	);
}

#[test]
fn network_checks_cover_a_job_like_a_service() {
	let yaml = "services:\n  web:\n    image: nginx\n    networks: [backend]\nnetworks:\n  backend:\n    internal: true\njobs:\n  migrate:\n    image: alpine\n    triggers: {manual: true}\n";
	let findings = report_for(yaml);
	assert!(
		of_check(&findings, "default_network")
			.iter()
			.any(|(service, _)| *service == "migrate"),
		"a job that names no network joins the default network: {findings:#?}"
	);
}

#[test]
fn network_checks_cover_a_pre_start_step() {
	let yaml = "services:\n  web:\n    image: nginx\n    networks: [backend]\n    pre_start:\n      - command: init\n        networks: [edge]\nnetworks:\n  backend:\n    internal: true\n  edge:\n    internal: false\n";
	let findings = report_for(yaml);
	assert!(
		of_check(&findings, "network_not_internal")
			.iter()
			.any(|(service, reason)| service.contains("pre_start") && reason.contains("`edge`")),
		"a step on a non-internal network must be named: {findings:#?}"
	);
}

#[test]
fn network_checks_stay_off_without_their_flags() {
	let file = parse_str("services:\n  web:\n    image: nginx\n").expect("compose parses");
	let findings = audit_file(&file, &[]).findings;
	for check in [
		"default_network",
		"network_not_internal",
		"external_network_unknown",
	] {
		assert!(
			of_check(&findings, check).is_empty(),
			"`{check}` is opt-in and must stay silent: {findings:#?}"
		);
	}
}

/// A project whose service `app` declares the ingress filter, loaded by the
/// public loader, which generates the filter as `app-ingress`.
fn filter_project() -> ComposeFile {
	let dir = tempfile::tempdir().expect("tempdir");
	std::fs::write(
		dir.path().join("ingress.policy"),
		"podup-ingress 1\npublic-host www.example.com\n",
	)
	.expect("the policy is written");
	let path = dir.path().join("docker-compose.yaml");
	std::fs::write(
		&path,
		"services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-ingress:\n      policy: \
		 ./ingress.policy\n      port: 3000\n      publish: \"127.0.0.1:8080\"\nnetworks:\n  inside:\n    \
		 internal: true\n",
	)
	.expect("the compose file is written");
	// The public loader generates the filter; the library's generator is not
	// reachable from the binary.
	podup::compose::parse_files_with_project_in(
		std::slice::from_ref(&path),
		&[],
		true,
		Some(dir.path()),
		None,
	)
	.expect("the declaration loads")
}

/// The generated filter of a service is not a container with a route out of
/// the project: it is the way in, and the service that declares it says what
/// it may reach.
#[test]
fn a_generated_filter_is_not_reported_as_a_container_with_a_route_out() {
	let file = filter_project();
	let findings =
		super::check_undeclared_outbound("app-ingress", &file.services["app-ingress"], &file);
	assert!(findings.is_empty(), "{findings:?}");
}

/// A filter keeps its exemption only while its owner declares the filter. Once
/// the declaration is gone, the marked filter is audited like any container.
#[test]
fn a_marked_filter_is_reported_once_its_owner_drops_the_declaration() {
	let mut file = filter_project();
	file.services.get_mut("app").expect("the owner").ingress = None;
	let findings =
		super::check_undeclared_outbound("app-ingress", &file.services["app-ingress"], &file);
	assert!(
		findings.iter().any(|f| f.check == "undeclared_outbound"),
		"{findings:?}"
	);
}

/// The mark must name the service the filter stands in front of. A filter
/// marked with another service's name is not excused.
#[test]
fn a_filter_marked_with_another_owner_is_reported() {
	let mut file = filter_project();
	file.services
		.get_mut("app-ingress")
		.expect("the filter")
		.unknown
		.insert(
			"x-podup-ingress-proxy".to_string(),
			serde_yaml::Value::String("other".to_string()),
		);
	let findings =
		super::check_undeclared_outbound("app-ingress", &file.services["app-ingress"], &file);
	assert!(
		findings.iter().any(|f| f.check == "undeclared_outbound"),
		"{findings:?}"
	);
}

/// A service whose name looks like a filter is not one without the mark, so
/// its route out is reported.
#[test]
fn a_service_named_like_a_filter_without_the_mark_is_reported() {
	let file = parse_str("services:\n  web:\n    image: nginx\n  web-ingress:\n    image: nginx\n")
		.expect("compose parses");
	let findings =
		super::check_undeclared_outbound("web-ingress", &file.services["web-ingress"], &file);
	assert!(
		findings.iter().any(|f| f.check == "undeclared_outbound"),
		"{findings:?}"
	);
}
