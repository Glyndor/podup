//! The checks a service's `x-podup-ingress:` declaration has to pass.

use crate::compose::types::ComposeFile;
use crate::error::Result;

use crate::parse_str;

#[path = "validate_network_tests.rs"]
mod network_tests;

/// The refusal a null declaration gets on every path that validates.
pub(super) const REFUSAL: &str =
	"service 'app' x-podup-ingress: a null value declares nothing; remove the key or write the declaration";

/// A project with one service that declares the filter. Every line of
/// `fields` is the body of the declaration, indented under the key.
pub(super) fn project(fields: &str) -> String {
	let mut out = String::from("services:\n  app:\n    image: x\n    x-podup-ingress:\n");
	for line in fields.lines() {
		out.push_str("      ");
		out.push_str(line);
		out.push('\n');
	}
	out
}

/// The project of [`project`], with the fields of a declaration that change
/// nothing.
pub(super) fn plain() -> String {
	project("policy: ./ingress.policy\nport: 3000\npublish: \"127.0.0.1:8080\"")
}

/// The project of [`plain`], with the service's own keys added after the
/// declaration.
pub(super) fn with_service_keys(extra: &str) -> String {
	format!("{}{extra}", plain())
}

/// The policy names the declarations of these tests write. Each one holds a
/// valid policy, so a refusal comes from the declaration and not from the file.
const POLICY_NAMES: [&str; 10] = [
	"ingress.policy",
	"base.policy",
	"app.policy",
	"a.policy",
	"i.policy",
	"p",
	"s.policy",
	"w.policy",
	"web.policy",
	"step.policy",
];

/// The text of a valid policy file.
const VALID_POLICY: &str = "podup-ingress 1\npublic-host www.example.com\n";

/// A project directory holding a valid policy under every name of
/// [`POLICY_NAMES`].
fn policy_dir() -> tempfile::TempDir {
	let dir = tempfile::tempdir().expect("a temporary directory");
	for name in POLICY_NAMES {
		std::fs::write(dir.path().join(name), VALID_POLICY).expect("the policy is written");
	}
	dir
}

/// The first error of the checks the parser runs on a declaration, in the order
/// `parsing.rs` runs them: `checked`, the semantic pass that came before, and
/// then `add_ingress` on the file it accepts. `None` when both pass.
fn first_error(file: &mut ComposeFile, checked: Result<()>) -> Option<String> {
	if let Err(error) = checked {
		return Some(error.to_string());
	}
	let dir = policy_dir();
	crate::compose::ingress::add_ingress(file, dir.path())
		.err()
		.map(|error| error.to_string())
}

/// The error the declaration is refused with.
pub(super) fn error_of(yaml: &str) -> String {
	let mut file: ComposeFile = parse_str(yaml).expect("the project parses");
	crate::compose::normalize_default_network(&mut file);
	let checked = super::validate(&file);
	first_error(&mut file, checked).expect("the declaration must be refused")
}

/// The same checks, on a project that passes them.
pub(super) fn accepts(yaml: &str) {
	let mut file: ComposeFile = parse_str(yaml).expect("the project parses");
	crate::compose::normalize_default_network(&mut file);
	super::validate(&file).unwrap_or_else(|error| panic!("the declaration must pass: {error}"));
}

/// The error the whole file is refused with, as the loader reports it.
pub(super) fn load_error(yaml: &str) -> String {
	let mut file: ComposeFile = parse_str(yaml).expect("the project parses");
	crate::compose::normalize_default_network(&mut file);
	let checked = crate::compose::resolve::validate::validate(&file);
	first_error(&mut file, checked).expect("the declaration must be refused")
}

#[test]
fn a_service_without_the_declaration_passes() {
	accepts("services:\n  app:\n    image: x\n");
}

#[test]
fn a_declaration_without_a_pack_passes() {
	accepts(&plain());
}

#[test]
fn the_pack_may_be_the_word_none() {
	accepts(&project(
		"policy: ./ingress.policy\nport: 3000\npublish: \"127.0.0.1:8080\"\npack: none",
	));
}

#[test]
fn the_pack_may_be_a_named_one() {
	accepts(&project(
		"policy: ./ingress.policy\nport: 3000\npublish: \"127.0.0.1:8080\"\npack:\n  name: \
		 baseline\n  version: \"1.0.0\"\n  digest: \
		 \"sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\"",
	));
}

#[test]
fn the_publish_may_be_an_ipv6_address() {
	accepts(&project(
		"policy: ./ingress.policy\nport: 3000\npublish: \"[::1]:80\"",
	));
}

#[test]
fn a_publish_without_an_address_is_refused() {
	let error = error_of(&project(
		"policy: ./ingress.policy\nport: 3000\npublish: \"8080\"",
	));
	assert!(
		error.contains(
			"service 'app' x-podup-ingress: publish must be IP:PORT with an explicit IP address"
		),
		"{error}"
	);
}

#[test]
fn a_publish_with_a_host_name_is_refused() {
	let error = error_of(&project(
		"policy: ./ingress.policy\nport: 3000\npublish: \"localhost:80\"",
	));
	assert!(
		error.contains(
			"service 'app' x-podup-ingress: publish must be IP:PORT with an explicit IP address"
		),
		"{error}"
	);
}

#[test]
fn a_publish_with_a_port_of_zero_is_refused() {
	let error = error_of(&project(
		"policy: ./ingress.policy\nport: 3000\npublish: \"127.0.0.1:0\"",
	));
	assert!(
		error.contains(
			"service 'app' x-podup-ingress: publish must be IP:PORT with an explicit IP address"
		),
		"{error}"
	);
}

#[test]
fn a_port_of_zero_is_refused() {
	let error = error_of(&project(
		"policy: ./ingress.policy\nport: 0\npublish: \"127.0.0.1:8080\"",
	));
	assert!(
		error.contains("service 'app' x-podup-ingress: port must be 1 to 65535"),
		"{error}"
	);
}

#[test]
fn a_pack_word_other_than_none_is_refused() {
	let error = error_of(&project(
		"policy: ./ingress.policy\nport: 3000\npublish: \"127.0.0.1:8080\"\npack: off",
	));
	assert!(
		error.contains(
			"service 'app' x-podup-ingress: pack must be none or {name, version, digest}"
		),
		"{error}"
	);
}

#[test]
fn a_service_that_also_publishes_a_port_is_refused() {
	let error = error_of(&with_service_keys("    ports: [\"8080:80\"]\n"));
	assert!(
		error.contains(
			"service 'app' x-podup-ingress: the service also declares ports; move the published \
			 port to publish and remove ports"
		),
		"{error}"
	);
}

#[test]
fn a_service_with_a_network_mode_is_refused() {
	let error = error_of(&with_service_keys("    network_mode: host\n"));
	assert!(
		error.contains(
			"service 'app' x-podup-ingress: network_mode shares or replaces the service network; \
			 remove it"
		),
		"{error}"
	);
}

#[test]
fn a_service_in_pod_mode_is_refused() {
	let error = error_of(&format!("x-podman-pod: true\n{}", plain()));
	assert!(
		error.contains(
			"service 'app' x-podup-ingress: pod mode is not supported; remove one of them"
		),
		"{error}"
	);
}

#[test]
fn a_job_that_declares_the_filter_is_refused() {
	let yaml = "services:\n  app:\n    image: x\njobs:\n  j:\n    image: y\n    triggers: \
	            {manual: true}\n    x-podup-ingress:\n      policy: ./ingress.policy\n      port: \
	            3000\n      publish: \"127.0.0.1:8080\"\n";
	let error = error_of(yaml);
	assert!(
		error.contains("job 'j' x-podup-ingress: is supported on services only"),
		"{error}"
	);
}

#[test]
fn an_init_step_that_declares_the_filter_is_refused() {
	let yaml = with_service_keys(
		"    pre_start:\n      - image: y\n        x-podup-ingress:\n          policy: \
		 ./step.policy\n          port: 3000\n          publish: \"127.0.0.1:8081\"\n",
	);
	let error = error_of(&yaml);
	assert!(
		error.contains("service 'app/pre_start[1]' x-podup-ingress: is supported on services only"),
		"{error}"
	);
}

#[test]
fn two_services_publishing_on_the_same_address_are_refused() {
	let yaml = "services:\n  app:\n    image: x\n    x-podup-ingress:\n      policy: \
	            ./ingress.policy\n      port: 3000\n      publish: \"127.0.0.1:8080\"\n  web:\n    \
	            image: y\n    x-podup-ingress:\n      policy: ./web.policy\n      port: 4000\n      \
	            publish: \"127.0.0.1:8080\"\n";
	let error = error_of(yaml);
	assert!(
		error.contains(
			"service 'web' x-podup-ingress: publish 127.0.0.1:8080 is already used by service 'app'"
		),
		"{error}"
	);
}

#[test]
fn an_unknown_key_in_the_declaration_is_a_parse_error() {
	let yaml = "services:\n  app:\n    image: x\n    x-podup-ingress:\n      polcy: \
	            ./ingress.policy\n      port: 3000\n      publish: \"127.0.0.1:8080\"\n";
	let error = parse_str(yaml)
		.expect_err("the unknown key must fail")
		.to_string();
	assert!(error.contains("failed to parse compose file"), "{error}");
}

/// The two-service project of a clash: `app` publishes `first`, `web` `second`.
pub(super) fn two_publishing(first: &str, second: &str) -> String {
	format!(
		"services:\n  app:\n    image: x\n    x-podup-ingress:\n      policy: ./a.policy\n      port: 3000\n      publish: \"{first}\"\n  web:\n    image: y\n    x-podup-ingress:\n      policy: ./w.policy\n      port: 4000\n      publish: \"{second}\"\n"
	)
}

#[test]
fn one_address_written_two_ways_is_refused() {
	let error = error_of(&two_publishing("[::1]:80", "[0:0:0:0:0:0:0:1]:80"));
	assert!(
		error.contains(
			"service 'web' x-podup-ingress: publish [0:0:0:0:0:0:0:1]:80 is already used by service 'app'"
		),
		"{error}"
	);
	let error = error_of(&two_publishing("127.0.0.1:8080", "127.0.0.1:08080"));
	assert!(
		error.contains(
			"service 'web' x-podup-ingress: publish 127.0.0.1:08080 is already used by service 'app'"
		),
		"{error}"
	);
}

#[test]
fn a_v4_wildcard_and_a_specific_v4_address_on_one_port_are_refused() {
	let error = error_of(&two_publishing("0.0.0.0:8080", "127.0.0.1:8080"));
	assert!(
		error.contains(
			"service 'web' x-podup-ingress: publish 127.0.0.1:8080 is already used by service 'app'"
		),
		"{error}"
	);
}

#[test]
fn a_v6_wildcard_and_a_specific_v6_address_on_one_port_are_refused() {
	let error = error_of(&two_publishing("[::]:8080", "[::1]:8080"));
	assert!(
		error.contains(
			"service 'web' x-podup-ingress: publish [::1]:8080 is already used by service 'app'"
		),
		"{error}"
	);
}

#[test]
fn a_v6_wildcard_and_a_v4_address_on_one_port_are_refused() {
	// Decided: the v6 wildcard is dual-stack, so it can take an IPv4 address on
	// the same port too.
	let error = error_of(&two_publishing("[::]:8080", "127.0.0.1:8080"));
	assert!(
		error.contains(
			"service 'web' x-podup-ingress: publish 127.0.0.1:8080 is already used by service 'app'"
		),
		"{error}"
	);
}

#[test]
fn different_addresses_and_ports_are_accepted() {
	accepts(&two_publishing("127.0.0.1:8080", "127.0.0.2:8080"));
	accepts(&two_publishing("127.0.0.1:8080", "127.0.0.1:9090"));
	accepts(&two_publishing("[::1]:8080", "127.0.0.1:8080"));
	// Decided: a v4 wildcard does not reach an IPv6 address, so these do not clash.
	accepts(&two_publishing("0.0.0.0:8080", "[::1]:8080"));
}

/// The project of [`plain`] plus a service `app-ingress` carrying `mark`, the
/// way a file would name a filter by hand.
pub(super) fn with_marked_service(name: &str, mark: &str) -> String {
	format!(
		"{}  {name}:\n    image: y\n    x-podup-ingress-proxy: {mark}\n",
		plain()
	)
}

/// The project of [`plain`] with `fields` replacing its declaration.
pub(super) fn declaring(fields: &str) -> String {
	project(fields)
}

#[test]
fn a_pack_digest_that_is_not_a_digest_is_refused() {
	let digest = |value: &str| {
		declaring(&format!(
			"policy: ./ingress.policy\nport: 3000\npublish: \"127.0.0.1:8080\"\npack:\n  name: baseline\n  version: \"1.0.0\"\n  digest: \"{value}\""
		))
	};
	let error = error_of(&digest("not-a-digest"));
	assert!(
		error.contains("service 'app' x-podup-ingress: pack digest must be sha256: followed by 64 lower-case hex digits"),
		"{error}"
	);
	let upper = format!("sha256:{}", "A".repeat(64));
	let error = error_of(&digest(&upper));
	assert!(error.contains("pack digest must be sha256:"), "{error}");
	let short = format!("sha256:{}", "a".repeat(63));
	let error = error_of(&digest(&short));
	assert!(error.contains("pack digest must be sha256:"), "{error}");
}

#[test]
fn a_memory_limit_that_is_not_a_size_is_refused() {
	let error = error_of(&declaring(
		"policy: ./ingress.policy\nport: 3000\npublish: \"127.0.0.1:8080\"\nmem_limit: \"not-a-size\"",
	));
	assert!(
		error.contains(
			"service 'app' x-podup-ingress: mem_limit \"not-a-size\" is not a valid memory amount"
		),
		"{error}"
	);
	accepts(&declaring(
		"policy: ./ingress.policy\nport: 3000\npublish: \"127.0.0.1:8080\"\nmem_limit: \"512m\"",
	));
}

#[test]
fn a_cpu_limit_that_is_not_a_number_is_refused() {
	let error = error_of(&declaring(
		"policy: ./ingress.policy\nport: 3000\npublish: \"127.0.0.1:8080\"\ncpus: \"many\"",
	));
	assert!(
		error.contains("service 'app' x-podup-ingress: cpus \"many\" is not a valid CPU count"),
		"{error}"
	);
	accepts(&declaring(
		"policy: ./ingress.policy\nport: 3000\npublish: \"127.0.0.1:8080\"\ncpus: \"0.5\"",
	));
}

#[test]
fn an_empty_policy_is_refused() {
	let error = error_of(&declaring(
		"policy: \"\"\nport: 3000\npublish: \"127.0.0.1:8080\"",
	));
	assert!(
		error.contains("service 'app' x-podup-ingress: policy must name a policy file"),
		"{error}"
	);
}

#[test]
fn a_publish_port_above_65535_is_refused() {
	let error = error_of(&declaring(
		"policy: ./ingress.policy\nport: 3000\npublish: \"127.0.0.1:65536\"",
	));
	assert!(
		error.contains(
			"service 'app' x-podup-ingress: publish must be IP:PORT with an explicit IP address"
		),
		"{error}"
	);
}

#[test]
fn an_init_step_of_a_service_without_the_key_that_declares_it_is_refused() {
	let yaml = "services:\n  app:\n    image: x\n    pre_start:\n      - image: y\n        x-podup-ingress:\n          policy: ./s.policy\n          port: 3000\n          publish: \"127.0.0.1:8083\"\n";
	let error = error_of(yaml);
	assert!(
		error.contains("service 'app/pre_start[1]' x-podup-ingress: is supported on services only"),
		"{error}"
	);
}

#[test]
fn a_job_without_the_key_whose_init_step_declares_it_is_refused() {
	let yaml = "services:\n  app:\n    image: x\njobs:\n  j:\n    image: y\n    triggers: {manual: true}\n    pre_start:\n      - image: z\n        x-podup-ingress:\n          policy: ./s.policy\n          port: 3000\n          publish: \"127.0.0.1:8082\"\n";
	let error = error_of(yaml);
	assert!(
		error.contains("job 'j/pre_start[1]' x-podup-ingress: is supported on services only"),
		"{error}"
	);
}

#[test]
fn a_second_init_step_that_declares_the_key_is_named_by_its_position() {
	let yaml = "services:\n  app:\n    image: x\n    pre_start:\n      - image: y\n      - image: z\n        x-podup-ingress:\n          policy: ./s.policy\n          port: 3000\n          publish: \"127.0.0.1:8084\"\n";
	let error = error_of(yaml);
	assert!(
		error.contains("service 'app/pre_start[2]' x-podup-ingress: is supported on services only"),
		"{error}"
	);
}

#[test]
fn a_pack_without_a_digest_or_with_an_extra_key_is_a_parse_error() {
	let without = declaring(
		"policy: ./ingress.policy\nport: 3000\npublish: \"127.0.0.1:8080\"\npack:\n  name: baseline\n  version: \"1.0.0\"",
	);
	let extra = declaring(
		"policy: ./ingress.policy\nport: 3000\npublish: \"127.0.0.1:8080\"\npack:\n  name: b\n  version: v\n  digest: \"sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\"\n  extra: 1",
	);
	for yaml in [without, extra] {
		let error = parse_str(&yaml)
			.expect_err("the pack must not parse")
			.to_string();
		assert!(error.contains("failed to parse compose file"), "{error}");
	}
}

#[test]
fn an_ipv4_mapped_address_is_the_ipv4_address_it_stands_for() {
	let error = error_of(&two_publishing("[::ffff:127.0.0.1]:8080", "127.0.0.1:8080"));
	assert!(
		error.contains(
			"service 'web' x-podup-ingress: publish 127.0.0.1:8080 is already used by service 'app'"
		),
		"{error}"
	);
	let error = error_of(&two_publishing("[::ffff:0.0.0.0]:8080", "127.0.0.1:8080"));
	assert!(
		error.contains("is already used by service 'app'"),
		"{error}"
	);
}

#[test]
fn an_ipv4_mapped_address_does_not_reach_an_ipv6_address() {
	accepts(&two_publishing("[::ffff:127.0.0.1]:8080", "[::1]:8080"));
}

#[test]
fn a_whitespace_only_policy_is_refused() {
	let error = error_of(&declaring(
		"policy: \"   \"\nport: 3000\npublish: \"127.0.0.1:8080\"",
	));
	assert!(
		error.contains("service 'app' x-podup-ingress: policy must name a policy file"),
		"{error}"
	);
}

#[test]
fn a_digest_of_non_hex_characters_or_of_the_wrong_length_is_refused() {
	let digest = |value: &str| {
		declaring(&format!(
			"policy: ./ingress.policy\nport: 3000\npublish: \"127.0.0.1:8080\"\npack:\n  name: baseline\n  version: \"1.0.0\"\n  digest: \"{value}\""
		))
	};
	let error = error_of(&digest(&format!("sha256:{}", "g".repeat(64))));
	assert!(error.contains("pack digest must be sha256:"), "{error}");
	let error = error_of(&digest(&format!("sha256:{}", "a".repeat(65))));
	assert!(error.contains("pack digest must be sha256:"), "{error}");
}

#[test]
fn the_reverse_order_of_the_dual_stack_pair_is_refused() {
	let error = error_of(&two_publishing("127.0.0.1:8080", "[::]:8080"));
	assert!(
		error.contains(
			"service 'web' x-podup-ingress: publish [::]:8080 is already used by service 'app'"
		),
		"{error}"
	);
}

#[test]
fn a_default_network_entry_that_sets_an_option_is_refused_by_name() {
	let error = error_of(&with_service_keys(
		"    networks:\n      default:\n        aliases:\n          - api\n",
	));
	assert!(
		error.contains(
			"service 'app' x-podup-ingress: the default network entry sets aliases, which the filter cannot keep"
		),
		"{error}"
	);
}

#[test]
fn a_bare_default_network_entry_is_accepted() {
	accepts(&with_service_keys("    networks:\n      default:\n"));
}

#[test]
fn a_digest_in_upper_case_hex_is_refused_with_the_lower_case_message() {
	let error = error_of(&declaring(&format!(
		"policy: ./ingress.policy\nport: 3000\npublish: \"127.0.0.1:8080\"\npack:\n  name: baseline\n  version: \"1.0.0\"\n  digest: \"sha256:{}\"",
		"9FC4125AE1F4B510FE974B9EC496DF945EFF88E9FF1D416CA8D6A122312F0AFF"
	)));
	assert!(
		error.contains(
			"service 'app' x-podup-ingress: pack digest must be sha256: followed by 64 lower-case hex digits"
		),
		"{error}"
	);
}
