//! The effective policy: what the filter reads, and what is refused before it
//! is written.

use podup_ingress::packs;
use podup_ingress::policy::{Policy, Source, SourceKind};

use crate::compose::types::IngressSpec;

#[path = "operator_tests.rs"]
mod operator_tests;

/// A policy file the operator wrote: it names the host the service answers to.
const USER: &str = "podup-ingress 1\npublic-host www.example.com\n";

/// The declaration of a service that asks for a filter.
fn spec() -> IngressSpec {
	IngressSpec {
		policy: "./ingress.policy".to_string(),
		port: 3000,
		publish: "127.0.0.1:8080".to_string(),
		pack: None,
		mem_limit: None,
		cpus: None,
	}
}

/// A project directory holding a policy file of the given text.
fn project(policy: &str) -> tempfile::TempDir {
	let dir = tempfile::tempdir().expect("tempdir");
	std::fs::write(dir.path().join("ingress.policy"), policy).expect("write the policy");
	dir
}

/// The effective policy of a service whose declaration is `spec`, over a
/// project directory holding a policy file of the given text.
fn build(spec: &IngressSpec, policy: &str) -> String {
	let dir = project(policy);
	super::build("app", spec, dir.path()).expect("the policy is written")
}

/// The error a declaration is refused with.
fn error(spec: &IngressSpec, policy: &str) -> String {
	let dir = project(policy);
	super::build("app", spec, dir.path())
		.expect_err("the declaration must be refused")
		.to_string()
}

/// The digest of the baseline podup ships.
fn baseline_digest() -> String {
	let pack = packs::find("baseline", packs::DEFAULT_BASELINE).expect("the baseline");
	super::digest_of(pack.rules)
}

#[test]
fn a_declaration_without_a_pack_starts_from_the_baseline() {
	let text = build(&spec(), USER);
	assert!(
		text.starts_with(&format!(
			"podup-ingress 1\n# pack baseline {} {}\nidentity baseline@{}:",
			packs::DEFAULT_BASELINE,
			baseline_digest(),
			packs::DEFAULT_BASELINE
		)),
		"{text}"
	);
	assert!(
		text.contains("\nlisten 8080\nupstream app 3000\n"),
		"{text}"
	);
	assert!(
		text.contains("\ndeny base.double-slash form=double-slash\n"),
		"{text}"
	);
	assert!(
		text.contains("\ndeny base.env segment-prefix=.env\n"),
		"{text}"
	);
	assert!(
		text.contains("\nstrip base.client-identity client-ip"),
		"{text}"
	);
	assert!(text.contains("\npublic-host www.example.com\n"), "{text}");
}

#[test]
fn the_pack_none_gives_no_rules_at_all() {
	let mut spec = spec();
	spec.pack = Some(crate::compose::types::PackChoice::Word("none".to_string()));
	let text = build(&spec, USER);
	assert!(text.contains("\n# pack none\n"), "{text}");
	assert!(text.contains("\nidentity none@-:"), "{text}");
	assert!(!text.contains("base."), "{text}");
	assert!(text.contains("\npublic-host www.example.com\n"), "{text}");
}

#[test]
fn a_named_pack_is_checked_against_its_digest() {
	let mut spec = spec();
	spec.pack = Some(crate::compose::types::PackChoice::Named(
		crate::compose::types::PackRef {
			name: "baseline".to_string(),
			version: packs::DEFAULT_BASELINE.to_string(),
			digest: "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
				.to_string(),
		},
	));
	let message = error(&spec, USER);
	assert!(
		message.contains(&format!(
			"service 'app' x-podup-ingress: pack baseline {} has digest {}, not sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
			packs::DEFAULT_BASELINE,
			baseline_digest()
		)),
		"{message}"
	);
}

#[test]
fn an_unknown_pack_version_is_refused() {
	let mut spec = spec();
	spec.pack = Some(crate::compose::types::PackChoice::Named(
		crate::compose::types::PackRef {
			name: "baseline".to_string(),
			version: "9.9.9".to_string(),
			digest: baseline_digest(),
		},
	));
	let message = error(&spec, USER);
	assert!(
		message.contains("service 'app' x-podup-ingress: unknown pack baseline 9.9.9"),
		"{message}"
	);
}

#[test]
fn a_missing_policy_file_is_refused() {
	let mut spec = spec();
	spec.policy = "./nowhere.policy".to_string();
	let dir = tempfile::tempdir().expect("tempdir");
	let message = super::build("app", &spec, dir.path())
		.expect_err("the file is missing")
		.to_string();
	assert!(
		message.contains("service 'app' x-podup-ingress: cannot read the policy file:"),
		"{message}"
	);
}

#[test]
fn a_policy_file_over_the_bound_is_refused() {
	let big = format!("podup-ingress 1\n# {}\n", "x".repeat(65_536));
	let message = error(&spec(), &big);
	assert!(
		message.contains("service 'app' x-podup-ingress: the policy file is too large"),
		"{message}"
	);
}

#[test]
fn an_error_in_the_policy_names_the_line_of_the_operator() {
	let message = error(
		&spec(),
		"podup-ingress 1\npublic-host www.example.com\nfrobnicate x\n",
	);
	assert!(
		message.contains("service 'app' x-podup-ingress: policy: line 3: unknown directive"),
		"{message}"
	);
}

#[test]
fn a_policy_that_writes_the_generated_lines_is_refused() {
	let message = error(
		&spec(),
		"podup-ingress 1\nlisten 9090\npublic-host www.example.com\n",
	);
	assert!(
		message
			.contains("service 'app' x-podup-ingress: policy: line 2: only podup may write listen"),
		"{message}"
	);
}

#[test]
fn one_changed_line_of_the_operator_changes_the_identity() {
	let before = build(&spec(), USER);
	let after = build(
		&spec(),
		"podup-ingress 1\npublic-host www.example.com\nlimit headers 64\n",
	);
	let identity = |text: &str| {
		text.lines()
			.find(|line| line.starts_with("identity "))
			.expect("the text names the policy")
			.to_string()
	};
	assert_ne!(identity(&before), identity(&after));
}

#[test]
fn the_effective_text_reads_as_one_file_with_the_same_rules() {
	let text = build(&spec(), USER);
	let from_file = Policy::compose(&[Source {
		name: "policy",
		text: &text,
		kind: SourceKind::File,
	}])
	.expect("the text is a policy");
	let pack = packs::find("baseline", packs::DEFAULT_BASELINE).expect("the baseline");
	let generated = "podup-ingress 1\nlisten 8080\nupstream app 3000\n";
	let operator = USER;
	let from_sources = Policy::compose(&[
		Source {
			name: "generated",
			text: generated,
			kind: SourceKind::Generated,
		},
		Source {
			name: "baseline 1.0.0",
			text: pack.rules,
			kind: SourceKind::Pack,
		},
		Source {
			name: "policy",
			text: operator,
			kind: SourceKind::User,
		},
	])
	.expect("the sources are a policy");
	assert_eq!(from_file.denies, from_sources.denies);
	assert_eq!(from_file.strips, from_sources.strips);
	assert_eq!(from_file.hosts, from_sources.hosts);
	assert_eq!(from_file.listen, from_sources.listen);
	assert_eq!(from_file.upstream, from_sources.upstream);
}

#[test]
fn a_header_with_a_comment_is_left_out_of_the_effective_text() {
	let text = build(
		&spec(),
		"podup-ingress 1 # the policy of app\npublic-host www.example.com\n",
	);
	assert!(!text.contains("podup-ingress 1 #"), "{text}");
	let headers = text
		.lines()
		.filter(|line| line.starts_with("podup-ingress"))
		.count();
	assert_eq!(headers, 1, "{text}");
	Policy::compose(&[Source {
		name: "policy",
		text: &text,
		kind: SourceKind::File,
	}])
	.expect("the effective text is one policy");
}

#[test]
fn the_sets_the_operator_writes_replace_the_sets_of_the_pack() {
	let names =
		super::written_sets("podup-ingress 1\nset scripts /index.php\nset uploads /uploads/\n");
	assert!(names.contains("scripts"));
	assert!(names.contains("uploads"));
	let pack = "podup-ingress 1\nset scripts /index.php\ndeny a.x segment=vendor\n";
	let left = super::without_replaced_sets(pack, &names);
	assert!(!left.contains("set scripts"), "{left}");
	assert!(left.contains("deny a.x segment=vendor"), "{left}");
}

/// A project directory holding a policy file of the given bytes.
fn project_bytes(bytes: &[u8]) -> tempfile::TempDir {
	let dir = tempfile::tempdir().expect("tempdir");
	std::fs::write(dir.path().join("ingress.policy"), bytes).expect("write the policy");
	dir
}

/// The operator's policy padded with comment lines to exactly `len` bytes.
fn padded_to(len: usize) -> String {
	let mut text = USER.to_string();
	let mut left = len - text.len();
	while left > 1_001 {
		text.push('#');
		text.push_str(&"x".repeat(998));
		text.push('\n');
		left -= 1_000;
	}
	text.push('#');
	text.push_str(&"x".repeat(left - 2));
	text.push('\n');
	assert_eq!(text.len(), len);
	text
}

#[cfg(unix)]
#[test]
fn a_device_is_refused_at_once() {
	let mut spec = spec();
	spec.policy = "/dev/zero".to_string();
	let dir = tempfile::tempdir().expect("tempdir");
	let message = super::build("app", &spec, dir.path())
		.expect_err("a device is refused")
		.to_string();
	assert!(
		message.contains("service 'app' x-podup-ingress: cannot read the policy file:"),
		"{message}"
	);
}

#[test]
fn a_directory_is_refused_as_the_policy() {
	let dir = tempfile::tempdir().expect("tempdir");
	std::fs::create_dir(dir.path().join("ingress.policy")).expect("make the directory");
	let message = super::build("app", &spec(), dir.path())
		.expect_err("a directory is refused")
		.to_string();
	assert!(
		message.contains("service 'app' x-podup-ingress: cannot read the policy file:"),
		"{message}"
	);
}

#[cfg(unix)]
#[test]
fn a_link_to_a_valid_policy_is_refused() {
	let dir = project(USER);
	std::os::unix::fs::symlink(
		dir.path().join("ingress.policy"),
		dir.path().join("linked.policy"),
	)
	.expect("make the link");
	let mut spec = spec();
	spec.policy = "./linked.policy".to_string();
	let message = super::build("app", &spec, dir.path())
		.expect_err("a link is refused")
		.to_string();
	assert!(
		message.contains("service 'app' x-podup-ingress: cannot read the policy file:"),
		"{message}"
	);
}

#[test]
fn a_policy_of_the_bound_is_accepted_and_one_byte_more_is_refused() {
	// The `public-port` line podup writes for the publish address counts in the
	// text the filter reads, so the file that fills the bound with it is the
	// largest one accepted.
	let line = "public-port 8080\n".len();
	let at_bound = build(&spec(), &padded_to(65_536 - line));
	assert!(
		at_bound.contains("\npublic-host www.example.com\n"),
		"{at_bound}"
	);
	let message = error(&spec(), &padded_to(65_536 - line + 1));
	assert!(message.contains("the file is too large"), "{message}");
}

#[test]
fn bytes_that_are_not_text_are_refused() {
	let dir = project_bytes(&[0xff, 0xfe]);
	let message = super::build("app", &spec(), dir.path())
		.expect_err("the bytes are refused")
		.to_string();
	assert!(
		message.contains("service 'app' x-podup-ingress: the policy file is not text"),
		"{message}"
	);
}

#[test]
fn an_empty_policy_is_refused() {
	let message = error(&spec(), "");
	assert_eq!(
		message,
		"service 'app' x-podup-ingress: policy: the first line must be: podup-ingress 1"
	);
}

#[test]
fn an_operator_line_podup_writes_is_refused() {
	let message = error(
		&spec(),
		"podup-ingress 1\npublic-host www.example.com\nidentity baseline@1.0.0:000000000000\n",
	);
	assert!(
		message.contains(
			"service 'app' x-podup-ingress: policy: line 3: only podup may write identity"
		),
		"{message}"
	);
	let message = error(
		&spec(),
		"podup-ingress 1\npublic-host www.example.com\nupstream other 80\n",
	);
	assert!(
		message.contains(
			"service 'app' x-podup-ingress: policy: line 3: only podup may write upstream"
		),
		"{message}"
	);
}

/// The reason a service name the filter cannot call as a host is refused for.
const NAME_REASON: &str = "the filter calls the service by its name, and this name cannot be a host: it takes labels of 1 to 63 letters, digits, '-' or '_' that do not start or end with '-', and it cannot be a number or an address; rename the service";

#[test]
fn a_service_name_the_filter_cannot_call_as_a_host_is_refused() {
	let long = "a".repeat(64);
	let names = [
		long.as_str(),
		"123",
		"10.0.0.1",
		"0x1f",
		"web-",
		"a..b",
		"web.123",
	];
	for name in names {
		let dir = project(USER);
		let message = super::build(name, &spec(), dir.path())
			.expect_err(&format!("{name} must be refused"))
			.to_string();
		assert_eq!(
			message,
			format!("service '{name}' x-podup-ingress: {NAME_REASON}")
		);
	}
}

#[test]
fn a_service_name_the_filter_can_call_as_a_host_is_accepted() {
	let long = "a".repeat(63);
	// The upstream line holds the name as the compose file writes it, `Web` included.
	let names = [long.as_str(), "web_app", "web.internal", "1web", "Web"];
	for name in names {
		let dir = project(USER);
		let text = super::build(name, &spec(), dir.path()).expect("the name is accepted");
		assert!(
			text.contains(&format!("\nupstream {name} 3000\n")),
			"{text}"
		);
	}
}

/// The effective policy of a filter that publishes on `publish`, written from
/// the operator's file `operator`.
fn build_with_publish(publish: &str, operator: &str) -> String {
	let dir = project(operator);
	let spec = IngressSpec {
		publish: publish.to_string(),
		..spec()
	};
	super::build("app", &spec, dir.path()).expect("the policy is written")
}

/// The `public-port` lines of an effective policy.
fn public_lines(text: &str) -> Vec<&str> {
	text.lines()
		.filter(|line| line.starts_with("public-port "))
		.collect()
}

#[test]
fn the_port_of_the_publish_address_is_written_as_a_public_port() {
	let text = build_with_publish("127.0.0.1:18092", USER);
	assert_eq!(public_lines(&text), ["public-port 18092"]);
}

#[test]
fn a_publish_on_port_443_is_written_and_the_filter_drops_the_default() {
	let text = build_with_publish("127.0.0.1:443", USER);
	assert_eq!(public_lines(&text), ["public-port 443"]);
}

#[test]
fn a_publish_on_an_ipv6_address_is_written_with_its_port() {
	let text = build_with_publish("[::1]:8443", USER);
	assert_eq!(public_lines(&text), ["public-port 8443"]);
}

#[test]
fn a_public_port_the_operator_writes_is_not_written_twice() {
	let text = build_with_publish("127.0.0.1:18092", &format!("{USER}public-port 18092\n"));
	assert_eq!(public_lines(&text), ["public-port 18092"]);
}

#[test]
fn thirty_two_operator_public_ports_that_leave_no_room_refuse_the_publish_port() {
	let mut operator = USER.to_string();
	for port in 1000..1032 {
		operator.push_str(&format!("public-port {port}\n"));
	}
	let dir = project(&operator);
	let spec = IngressSpec {
		publish: "127.0.0.1:18092".to_string(),
		..spec()
	};
	let message = super::build("app", &spec, dir.path())
		.expect_err("the publish port has no public-port line to go in")
		.to_string();
	assert!(
		message.contains(
			"service 'app' x-podup-ingress: the publish port 18092 needs a public-port line"
		),
		"{message}"
	);
	assert!(
		message.contains("already holds 32 public-port lines"),
		"{message}"
	);
}

#[test]
fn thirty_two_operator_public_ports_that_include_the_publish_port_are_accepted() {
	let mut operator = USER.to_string();
	for port in 1000..1031 {
		operator.push_str(&format!("public-port {port}\n"));
	}
	operator.push_str("public-port 18092\n");
	let text = build_with_publish("127.0.0.1:18092", &operator);
	assert_eq!(public_lines(&text).len(), 32);
	assert_eq!(
		public_lines(&text)
			.iter()
			.filter(|l| **l == "public-port 18092")
			.count(),
		1
	);
}

#[test]
fn a_public_port_the_operator_writes_with_a_comment_is_not_written_again() {
	let text = build_with_publish(
		"127.0.0.1:18092",
		&format!("{USER}public-port 18092 # front door\n"),
	);
	assert_eq!(public_lines(&text), ["public-port 18092 # front door"]);
}

#[test]
fn an_operator_set_replaces_the_pack_set_of_the_same_name() {
	let pack = packs::find("php", "1.0.0").expect("the php pack");
	let mut spec = spec();
	spec.pack = Some(crate::compose::types::PackChoice::Named(
		crate::compose::types::PackRef {
			name: "php".to_string(),
			version: "1.0.0".to_string(),
			digest: super::digest_of(pack.rules),
		},
	));
	let dir = project(&format!("{USER}set scripts /app.php\n"));
	let text = super::build("app", &spec, dir.path()).expect("the policy is written");
	assert!(text.contains("set scripts /app.php\n"), "{text}");
	assert!(!text.contains("set scripts /index.php"), "{text}");
}
