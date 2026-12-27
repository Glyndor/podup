//! Coverage for the `private_port_published` check: explicit declarations in
//! `x-podup-private-ports`, matched against the `ports:` of the declared
//! service. Declarations are never inferred from names or port numbers.

use podup::compose::types::PortMapping;
use podup::parse_str;
use podup::ports::parse_ports;

use crate::audit::{audit_file, Finding};

/// Run every check against `yaml` and return the findings. The check is
/// always on, so no opt-in flag is passed.
fn report_for(yaml: &str) -> Vec<Finding> {
	let file = parse_str(yaml).expect("compose parses");
	audit_file(&file, &[]).findings
}

/// The reasons of the `private_port_published` findings, in order.
fn private_reasons(findings: &[Finding]) -> Vec<&str> {
	findings
		.iter()
		.filter(|f| f.check == "private_port_published")
		.map(|f| f.reason.as_str())
		.collect()
}

/// Whether the reasons hold exactly one finding and that finding names every
/// one of `texts`.
fn one_finding_naming(reasons: &[&str], texts: &[&str]) -> bool {
	reasons.len() == 1 && texts.iter().all(|text| reasons[0].contains(text))
}

/// A web service and an FPM listener declared private to it.
fn fpm_with_ports(ports: &str) -> String {
	format!(
		"x-podup-private-ports:\n  fpm: [\"9000/tcp\"]\nservices:\n  fpm:\n    image: php-fpm\n    {ports}\n"
	)
}

#[test]
fn private_port_published_flags_engine_assigned_host_port() {
	let findings = report_for(&fpm_with_ports("ports: [\"9000\"]"));
	let reasons = private_reasons(&findings);
	assert_eq!(reasons.len(), 1, "one publication expected: {findings:#?}");
	assert!(
		reasons[0].contains("9000/tcp") && reasons[0].contains("\"9000\""),
		"reason must name the declaration and the entry: {}",
		reasons[0]
	);
}

#[test]
fn private_port_published_flags_long_form_publication() {
	let findings = report_for(&fpm_with_ports(
		"ports:\n      - target: 9000\n        published: 19000",
	));
	assert_eq!(
		private_reasons(&findings).len(),
		1,
		"long form publication must fire: {findings:#?}"
	);
}

#[test]
fn private_port_published_flags_port_in_range() {
	let findings = report_for(&fpm_with_ports("ports: [\"19000-19010:9000-9010\"]"));
	assert_eq!(
		private_reasons(&findings).len(),
		1,
		"a range containing 9000 must fire: {findings:#?}"
	);
}

#[test]
fn private_port_published_flags_loopback_publication() {
	let findings = report_for(&fpm_with_ports("ports: [\"127.0.0.1:19000:9000\"]"));
	assert_eq!(
		private_reasons(&findings).len(),
		1,
		"a loopback publication is still a host publication: {findings:#?}"
	);
}

#[test]
fn private_port_published_flags_ipv6_publication() {
	let findings = report_for(&fpm_with_ports("ports: [\"[::1]:19000:9000\"]"));
	assert_eq!(
		private_reasons(&findings).len(),
		1,
		"an IPv6 publication must fire: {findings:#?}"
	);
}

#[test]
fn private_port_published_ignores_expose_only() {
	let findings = report_for(&fpm_with_ports("expose: [\"9000\"]"));
	assert!(
		private_reasons(&findings).is_empty(),
		"`expose:` is not a publication: {findings:#?}"
	);
}

#[test]
fn private_port_published_ignores_undeclared_service() {
	// `web` publishes 9000 but nothing declares it private; only `fpm` is
	// declared, and `fpm` publishes nothing.
	let yaml = "x-podup-private-ports:\n  fpm: [\"9000/tcp\"]\nservices:\n  fpm:\n    image: php-fpm\n  web:\n    image: nginx\n    ports: [\"9000\"]\n";
	let findings = report_for(yaml);
	assert!(
		private_reasons(&findings).is_empty(),
		"an undeclared service must not fire: {findings:#?}"
	);
}

#[test]
fn private_port_published_requires_matching_protocol_and_port() {
	// Declared udp, published tcp: no match.
	let udp = report_for(
		"x-podup-private-ports:\n  fpm: [\"9000/udp\"]\nservices:\n  fpm:\n    image: php-fpm\n    ports: [\"9000\"]\n",
	);
	assert!(
		private_reasons(&udp).is_empty(),
		"a tcp publication must not match a udp declaration: {udp:#?}"
	);
	// Declared 9000, published 8000: no match.
	let other = report_for(&fpm_with_ports("ports: [\"8000\"]"));
	assert!(
		private_reasons(&other).is_empty(),
		"an unrelated port must not match: {other:#?}"
	);
}

#[test]
fn private_port_published_reports_invalid_declarations() {
	// `fpm` is first in the file, so the file-level findings land under it.
	let yaml = "x-podup-private-ports:\n  fpm: [\"bad/tcp\", \"9000/sctp\", \"+9000/tcp\", \"0/tcp\"]\n  ghost: [\"80/tcp\"]\nservices:\n  fpm:\n    image: php-fpm\n";
	let findings = report_for(yaml);
	let reasons = private_reasons(&findings);
	assert!(
		reasons.iter().any(|r| r.contains("`bad/tcp`")),
		"the invalid value must be named: {reasons:#?}"
	);
	assert!(
		reasons.iter().any(|r| r.contains("`9000/sctp`")),
		"an unknown protocol must be named: {reasons:#?}"
	);
	assert!(
		reasons.iter().any(|r| r.contains("`+9000/tcp`")),
		"a signed port must be rejected: {reasons:#?}"
	);
	assert!(
		reasons.iter().any(|r| r.contains("`0/tcp`")),
		"port 0 must be rejected: {reasons:#?}"
	);
	assert!(
		reasons
			.iter()
			.any(|r| r.contains("`ghost`") && r.contains("does not define")),
		"a missing service must be named: {reasons:#?}"
	);
}

#[test]
fn private_port_published_reports_a_non_mapping_once() {
	let yaml = "x-podup-private-ports: [\"9000/tcp\"]\nservices:\n  fpm:\n    image: php-fpm\n    ports: [\"9000\"]\n  web:\n    image: nginx\n";
	let findings = report_for(yaml);
	let reasons = private_reasons(&findings);
	assert_eq!(
		reasons.len(),
		1,
		"a non-mapping extension is one finding, not one per service: {findings:#?}"
	);
	assert!(
		reasons[0].contains("is not a mapping"),
		"reason must say the shape is wrong: {}",
		reasons[0]
	);
}

#[test]
fn private_port_published_reports_shared_namespace_boundary() {
	for mode in ["host", "service:other", "container:abc"] {
		let yaml = format!(
			"x-podup-private-ports:\n  fpm: [\"9000/tcp\"]\nservices:\n  other:\n    image: nginx\n  fpm:\n    image: php-fpm\n    network_mode: \"{mode}\"\n"
		);
		let findings = report_for(&yaml);
		let reasons = private_reasons(&findings);
		assert_eq!(
			reasons.len(),
			1,
			"one boundary finding for `{mode}`: {findings:#?}"
		);
		assert!(
			reasons[0].contains("not established") && reasons[0].contains(mode),
			"the boundary must be named and privacy not claimed for `{mode}`: {}",
			reasons[0]
		);
		assert!(
			!reasons[0].contains("published on the host"),
			"a shared namespace must not be reported as a publication: {}",
			reasons[0]
		);
	}
}

#[test]
fn private_port_published_reports_a_bare_colon_entry_as_unreadable() {
	// A malformed `":"` names no port that can be read: it is reported as
	// unknown, never as a publication and never silently ignored.
	let findings = report_for(&fpm_with_ports("ports: [\":\"]"));
	let reasons = private_reasons(&findings);
	assert_eq!(
		reasons.len(),
		1,
		"one unreadable-entry finding: {findings:#?}"
	);
	assert!(reasons[0].contains("cannot be read"), "{}", reasons[0]);
	assert!(!reasons[0].contains("published on"), "{}", reasons[0]);
}

// The short-form container-port forms podup accepts (`parse_short` in
// `internal/parsing/values/ports.rs`): every one must be read as publishing
// its container port, and a range must match only the ports it contains.

#[test]
fn private_port_published_flags_address_with_engine_assigned_host_port() {
	// `ip::container`: the runtime picks the host port on that address.
	let findings = report_for(&fpm_with_ports("ports: [\"127.0.0.1::9000\"]"));
	assert_eq!(
		private_reasons(&findings).len(),
		1,
		"`ip::container` must fire: {findings:#?}"
	);
}

#[test]
fn private_port_published_flags_bracketed_ipv6_with_engine_assigned_host_port() {
	let findings = report_for(&fpm_with_ports("ports: [\"[::1]::9000\"]"));
	assert_eq!(
		private_reasons(&findings).len(),
		1,
		"`[ipv6]::container` must fire: {findings:#?}"
	);
}

#[test]
fn private_port_published_flags_host_range_to_a_single_container_port() {
	// Every host port of the range publishes container port 9000.
	let findings = report_for(&fpm_with_ports("ports: [\"19000-19010:9000\"]"));
	assert_eq!(
		private_reasons(&findings).len(),
		1,
		"`host_range:container` must fire: {findings:#?}"
	);
}

#[test]
fn private_port_published_flags_container_range_without_host_port() {
	let findings = report_for(&fpm_with_ports("ports: [\"8990-9010\"]"));
	assert_eq!(
		private_reasons(&findings).len(),
		1,
		"a container range with no host side must fire: {findings:#?}"
	);
}

#[test]
fn private_port_published_flags_container_range_with_protocol_suffix() {
	let findings = report_for(&fpm_with_ports("ports: [\"8990-9010/tcp\"]"));
	assert_eq!(
		private_reasons(&findings).len(),
		1,
		"a container range with `/tcp` must fire for a tcp declaration: {findings:#?}"
	);
}

#[test]
fn private_port_published_ignores_a_container_range_without_the_port() {
	let findings = report_for(&fpm_with_ports("ports: [\"9100-9110\"]"));
	assert!(
		private_reasons(&findings).is_empty(),
		"a range that does not contain 9000 must not fire: {findings:#?}"
	);
}

#[test]
fn private_port_published_uses_the_port_parser_reading() {
	for entry in [
		" 9000 : 9000 ",
		"127.0.0.1:8080:9000",
		"[::1]:8080:9000",
		"8999-9001",
		"9000/TCP",
		"bad-port",
	] {
		let parsed = parse_ports(&[PortMapping::Short(entry.to_string())]);
		let parser_matches = parsed.as_ref().is_ok_and(|ports| {
			ports.iter().any(|port| {
				port.container_port == 9000 && port.protocol.eq_ignore_ascii_case("tcp")
			})
		});
		let findings = report_for(&fpm_with_ports(&format!("ports: [\"{entry}\"]")));
		if parsed.is_err() {
			assert!(
				private_reasons(&findings)
					.iter()
					.any(|r| r.contains("cannot be read")),
				"parser rejected {entry:?}: {findings:#?}"
			);
		} else if parser_matches {
			assert_eq!(
				private_reasons(&findings).len(),
				1,
				"{entry:?}: {findings:#?}"
			);
		} else {
			assert!(
				private_reasons(&findings).is_empty(),
				"{entry:?}: {findings:#?}"
			);
		}
	}
}

#[test]
fn private_port_published_does_not_infer_type_from_entry_text() {
	let findings = report_for(&fpm_with_ports("ports: [\"cannot be read, 9000\"]"));
	let reasons = private_reasons(&findings);
	assert_eq!(
		reasons.len(),
		1,
		"unreadable entry should be reported: {findings:#?}"
	);
	assert_eq!(
		reasons[0],
		"declared private port 9000/tcp: the `ports` entry \"cannot be read, 9000\" cannot be read, so whether it is published is unknown"
	);
}

#[test]
fn private_port_published_finding_is_on_service_not_pre_start_step() {
	let findings = report_for("x-podup-private-ports:\n  fpm: [\"9000/tcp\"]\nservices:\n  fpm:\n    image: php-fpm\n    ports: [\"9000\"]\n    pre_start:\n      - command: init\n");
	let reasons: Vec<_> = findings
		.iter()
		.filter(|f| f.check == "private_port_published")
		.collect();
	assert_eq!(
		reasons.len(),
		1,
		"one service finding expected: {findings:#?}"
	);
	assert_eq!(reasons[0].service, "fpm");
}

// The declaration list itself: what one entry of it names, and what a
// declaration written twice names. One entry is one declaration, and one
// declaration raises one finding per publication.

#[test]
fn private_port_published_reports_a_repeated_declaration_once() {
	// The same declaration twice is one declaration: one finding for the one
	// publication, not one for each repetition.
	let yaml = "x-podup-private-ports:\n  fpm: [\"9000/tcp\", \"9000/tcp\"]\nservices:\n  fpm:\n    image: php-fpm\n    ports: [\"9000\"]\n";
	let report = report_for(yaml);
	let reasons = private_reasons(&report);
	assert!(
		one_finding_naming(&reasons, &["9000/tcp", "\"9000\""]),
		"a repeated declaration raises one finding: {reasons:#?}"
	);
}

#[test]
fn private_port_published_reports_a_declaration_that_is_not_a_list() {
	// `fpm: "9000/tcp"`: the entry names a service, but its value is one
	// string where the list belongs.
	let yaml =
		"x-podup-private-ports:\n  fpm: \"9000/tcp\"\nservices:\n  fpm:\n    image: php-fpm\n";
	let report = report_for(yaml);
	let reasons = private_reasons(&report);
	assert!(
		one_finding_naming(&reasons, &["`fpm`", "must be a list"]),
		"a declaration that is not a list is one finding: {reasons:#?}"
	);
}

#[test]
fn private_port_published_reports_a_numeric_entry_as_not_a_string() {
	// `fpm: [9000]`: the entry is a number, so it names no declaration and
	// the finding says so instead of quoting it.
	let yaml = "x-podup-private-ports:\n  fpm: [9000]\nservices:\n  fpm:\n    image: php-fpm\n";
	let report = report_for(yaml);
	let reasons = private_reasons(&report);
	assert!(
		one_finding_naming(&reasons, &["not a string", "`fpm`"]),
		"a numeric entry is reported as not a string: {reasons:#?}"
	);
}

#[test]
fn private_port_published_reports_a_key_that_is_not_a_service_name() {
	// `9000: ["80/tcp"]`: the key is a number, so it names no service.
	let yaml =
		"x-podup-private-ports:\n  9000: [\"80/tcp\"]\nservices:\n  fpm:\n    image: php-fpm\n";
	let report = report_for(yaml);
	let reasons = private_reasons(&report);
	assert!(
		one_finding_naming(&reasons, &["not a service name"]),
		"a key that is not a service name is one finding: {reasons:#?}"
	);
}

#[test]
fn private_port_published_rejects_a_port_above_the_range() {
	// `65536/tcp` names no port a container can listen on.
	let yaml =
		"x-podup-private-ports:\n  fpm: [\"65536/tcp\"]\nservices:\n  fpm:\n    image: php-fpm\n";
	let report = report_for(yaml);
	let reasons = private_reasons(&report);
	assert!(
		one_finding_naming(&reasons, &["`65536/tcp`"]),
		"a port above 65535 is rejected: {reasons:#?}"
	);
}

#[test]
fn private_port_published_rejects_port_zero() {
	// `0/tcp` names no port: port 0 is not a declaration.
	let yaml =
		"x-podup-private-ports:\n  fpm: [\"0/tcp\"]\nservices:\n  fpm:\n    image: php-fpm\n";
	let report = report_for(yaml);
	let reasons = private_reasons(&report);
	assert!(
		one_finding_naming(&reasons, &["`0/tcp`"]),
		"port 0 is rejected: {reasons:#?}"
	);
}

#[test]
fn private_port_published_accepts_an_uppercase_protocol() {
	// The protocol is case-insensitive: `9000/TCP` is a valid declaration, so
	// nothing is reported for it when the port is not published.
	let yaml =
		"x-podup-private-ports:\n  fpm: [\"9000/TCP\"]\nservices:\n  fpm:\n    image: php-fpm\n";
	let report = report_for(yaml);
	let reasons = private_reasons(&report);
	assert!(
		reasons.is_empty(),
		"an uppercase protocol is valid: {reasons:#?}"
	);
}

#[test]
fn private_port_published_rejects_a_declaration_with_a_leading_space() {
	// The port is read as digits only, so ` 9000` names no port.
	let yaml =
		"x-podup-private-ports:\n  fpm: [\" 9000/tcp\"]\nservices:\n  fpm:\n    image: php-fpm\n";
	let report = report_for(yaml);
	let reasons = private_reasons(&report);
	assert!(
		one_finding_naming(&reasons, &["` 9000/tcp`"]),
		"a port with a leading space is rejected: {reasons:#?}"
	);
}

#[test]
fn private_port_published_ignores_a_publication_with_another_protocol() {
	// The long form publishes `9000/udp`; the declaration says `9000/tcp`.
	let yaml = "x-podup-private-ports:\n  fpm: [\"9000/tcp\"]\nservices:\n  fpm:\n    image: php-fpm\n    ports:\n      - target: 9000\n        protocol: udp\n";
	let report = report_for(yaml);
	let reasons = private_reasons(&report);
	assert!(
		reasons.is_empty(),
		"a publication with another protocol is not the declared port: {reasons:#?}"
	);
}

#[test]
fn private_port_protocol_is_case_insensitive() {
	for entry in ["9000/TCP", "9000/Tcp", "9000/tcp"] {
		let yaml = format!(
			"x-podup-private-ports:\n  fpm: [\"{entry}\"]\nservices:\n  fpm:\n    image: php-fpm\n"
		);
		let findings = report_for(&yaml);
		assert!(
			!findings.iter().any(|f| f.reason.contains("PORT/PROTOCOL")),
			"{entry} is a valid declaration: {findings:#?}"
		);
	}
}

#[test]
fn an_uppercase_protocol_with_an_engine_assigned_port_is_published_on_an_assigned_host_port() {
	let yaml = "x-podup-private-ports:\n  fpm: [\"9000/TCP\"]\nservices:\n  fpm:\n    image: php-fpm\n    ports: [\"9000\"]\n";
	let findings = report_for(yaml);
	let reasons = private_reasons(&findings);
	assert_eq!(reasons.len(), 1, "{reasons:?}");
	assert!(reasons[0].contains("published on the host"), "{reasons:?}");
	assert!(reasons[0].contains("the engine assigns"), "{reasons:?}");
	assert!(!reasons[0].contains("cannot be read"), "{reasons:?}");
}

/// Run the checks on the file as the profiles narrow it, judging the
/// declarations against the file as written, the way `podup audit` does.
fn report_after_profiles(yaml: &str) -> Vec<Finding> {
	let declared = parse_str(yaml).expect("compose parses");
	let mut active = declared.clone();
	podup::retain_active_profiles(&mut active, &[]);
	let containers = crate::audit::audited_containers(&active);
	let base_dir = std::path::Path::new(crate::audit::TEST_BASE_DIR);
	crate::audit::audit_containers(&active, &declared, base_dir, &containers, &[]).findings
}

#[test]
fn a_declaration_for_a_service_behind_an_inactive_profile_is_not_reported_as_undefined() {
	let behind_profile = "x-podup-private-ports:\n  worker: [\"9000/tcp\"]\nservices:\n  web:\n    image: alpine\n  worker:\n    image: alpine\n    profiles: [batch]\n";
	let findings = report_after_profiles(behind_profile);
	let reasons = private_reasons(&findings);
	assert!(
		reasons.iter().all(|r| !r.contains("does not define")),
		"a service the file defines must not be reported as undefined: {reasons:?}"
	);

	// A name that no part of the file defines is still a finding.
	let undefined = behind_profile.replace("  worker: [", "  ghost: [");
	let findings = report_after_profiles(&undefined);
	let reasons = private_reasons(&findings);
	assert!(
		one_finding_naming(&reasons, &["ghost", "does not define"]),
		"{reasons:?}"
	);
}

#[test]
fn a_long_form_target_with_an_uppercase_protocol_is_published() {
	let yaml = "x-podup-private-ports:\n  fpm: [\"8080/tcp\"]\nservices:\n  fpm:\n    image: php-fpm\n    ports:\n      - target: 8080\n        protocol: TCP\n";
	let findings = report_for(yaml);
	let reasons = private_reasons(&findings);
	assert_eq!(reasons.len(), 1, "{reasons:?}");
	assert!(reasons[0].contains("published on the host"), "{reasons:?}");
	assert!(reasons[0].contains("long-form"), "{reasons:?}");
}
