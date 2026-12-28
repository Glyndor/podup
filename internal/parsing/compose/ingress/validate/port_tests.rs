//! The clash, publish, digest, limit and network answers of a declaration,
//! pinned one input at a time.

use super::tests::{accepts, error_of, project, with_service_keys};
use crate::compose::types::ComposeFile;
use crate::parse_str;

/// The text of a valid policy file.
const VALID_POLICY: &str = "podup-ingress 1\npublic-host www.example.com\n";

const PUBLISH_MESSAGE: &str = "publish must be IP:PORT with an explicit IP address";
const DIGEST_MESSAGE: &str = "pack digest must be sha256: followed by 64 lower-case hex digits";

/// One service of the project, under `name`, declaring a filter that publishes
/// `publish`.
fn declared(name: &str, publish: &str) -> String {
	format!(
		"  {name}:\n    image: x\n    x-podup-ingress:\n      policy: ./ingress.policy\n      port: 3000\n      publish: \"{publish}\"\n"
	)
}

/// A project whose only service is `app`, declaring a filter that publishes
/// `publish`.
fn app_publishing(publish: &str) -> String {
	format!("services:\n{}", declared("app", publish))
}

/// The project of [`app_publishing`], with a `web` service whose `ports` are
/// `ports`.
fn web_ports_beside_app(publish: &str, ports: &str) -> String {
	format!(
		"{}  web:\n    image: y\n    ports: [\"{ports}\"]\n",
		app_publishing(publish)
	)
}

/// A project whose `app` declares a php pack with the digest `digest`.
fn with_digest(digest: &str) -> String {
	format!(
		"services:\n  app:\n    image: x\n    x-podup-ingress:\n      policy: ./ingress.policy\n      port: 3000\n      publish: \"127.0.0.1:8080\"\n      pack:\n        name: php\n        version: 1.0.0\n        digest: \"{digest}\"\n"
	)
}

#[test]
fn an_ipv4_mapped_wildcard_port_of_another_service_clashes_with_a_loopback_publish() {
	let error = error_of(&web_ports_beside_app(
		"127.0.0.1:8080",
		"[::ffff:0.0.0.0]:8080:80",
	));
	assert!(
		error.contains(
			"service 'web' ports: host port 8080 is already used by service 'app' x-podup-ingress: publish 127.0.0.1:8080"
		),
		"{error}"
	);
}

#[test]
fn an_ipv6_wildcard_port_of_another_service_clashes_with_a_loopback_publish() {
	let error = error_of(&web_ports_beside_app("[::1]:8080", "[::]:8080:80"));
	assert!(
		error.contains(
			"service 'web' ports: host port 8080 is already used by service 'app' x-podup-ingress: publish [::1]:8080"
		),
		"{error}"
	);
}

#[test]
fn a_tcp_port_of_another_service_with_an_explicit_protocol_clashes_with_its_publish() {
	let error = error_of(&web_ports_beside_app(
		"127.0.0.1:8080",
		"127.0.0.1:8080:80/tcp",
	));
	assert!(
		error.contains(
			"service 'web' ports: host port 8080 is already used by service 'app' x-podup-ingress: publish 127.0.0.1:8080"
		),
		"{error}"
	);
}

#[test]
fn a_digest_with_a_non_ascii_letter_in_place_of_hex_is_refused() {
	let digest = format!("sha256:{}é", "a".repeat(62));
	assert_eq!(
		digest["sha256:".len()..].len(),
		64,
		"the digest is 64 bytes"
	);
	let error = error_of(&with_digest(&digest));
	assert!(error.contains(DIGEST_MESSAGE), "{error}");
}

#[test]
fn a_digest_with_an_upper_case_prefix_is_refused() {
	let error = error_of(&with_digest(&format!("SHA256:{}", "a".repeat(64))));
	assert!(error.contains(DIGEST_MESSAGE), "{error}");
}

#[test]
fn the_highest_port_number_with_a_publish_on_it_is_accepted() {
	accepts(
		"services:\n  app:\n    image: x\n    x-podup-ingress:\n      policy: ./ingress.policy\n      port: 65535\n      publish: \"127.0.0.1:65535\"\n",
	);
}

#[test]
fn the_lowest_port_number_is_accepted() {
	accepts(
		"services:\n  app:\n    image: x\n    x-podup-ingress:\n      policy: ./ingress.policy\n      port: 1\n      publish: \"127.0.0.1:8080\"\n",
	);
}

#[test]
fn a_publish_with_a_scoped_ipv6_address_is_refused() {
	let error = error_of(&app_publishing("[fe80::1%eth0]:8080"));
	assert!(error.contains(PUBLISH_MESSAGE), "{error}");
}

#[test]
fn a_publish_with_a_leading_space_is_refused() {
	let error = error_of(&app_publishing(" 127.0.0.1:8080"));
	assert!(error.contains(PUBLISH_MESSAGE), "{error}");
}

#[test]
fn an_empty_publish_is_refused() {
	let error = error_of(&app_publishing(""));
	assert!(error.contains(PUBLISH_MESSAGE), "{error}");
}

#[test]
fn a_clash_between_three_services_names_the_later_one_and_the_earlier_publisher() {
	let yaml = format!(
		"services:\n{}{}{}",
		declared("app", "127.0.0.1:8080"),
		declared("web", "127.0.0.1:9090"),
		declared("api", "127.0.0.1:8080"),
	);
	let error = error_of(&yaml);
	assert!(error.contains("service 'api'"), "{error}");
	assert!(error.contains("'app'"), "{error}");
	assert!(!error.contains("web"), "{error}");
}

#[test]
fn a_memory_limit_of_zero_is_refused_because_the_filter_needs_a_limit() {
	let error = error_of(&project(
		"policy: ./ingress.policy\nport: 3000\npublish: \"127.0.0.1:8080\"\nmem_limit: \"0\"",
	));
	assert!(
		error.contains("mem_limit \"0\" is not a valid memory amount"),
		"{error}"
	);
}

#[test]
fn a_cpu_limit_of_zero_is_refused_because_the_filter_needs_a_limit() {
	let error = error_of(&project(
		"policy: ./ingress.policy\nport: 3000\npublish: \"127.0.0.1:8080\"\ncpus: \"0\"",
	));
	assert!(
		error.contains("cpus \"0\" is not a valid CPU count"),
		"{error}"
	);
}

#[test]
fn limits_with_spaces_around_them_are_passed_to_the_filter_as_they_were_judged() {
	let yaml = project(
		"policy: ./ingress.policy\nport: 3000\npublish: \"127.0.0.1:8080\"\nmem_limit: \" 256m \"\ncpus: \" 2.0 \"",
	);
	accepts(&yaml);
	let filter = filter_of(&yaml);
	assert_eq!(filter.mem_limit.as_deref(), Some(" 256m "));
	assert_eq!(filter.cpus.as_deref(), Some(" 2.0 "));
}

#[test]
fn a_default_network_entry_with_no_aliases_is_accepted() {
	accepts(
		"services:\n  app:\n    image: x\n    x-podup-ingress:\n      policy: ./ingress.policy\n      port: 3000\n      publish: \"127.0.0.1:8080\"\n    networks:\n      default:\n        aliases: []\n",
	);
}

/// The filter that `add_ingress` generates for the declaration in `yaml`.
fn filter_of(yaml: &str) -> crate::compose::types::Service {
	let dir = tempfile::tempdir().expect("a temporary directory");
	std::fs::write(dir.path().join("ingress.policy"), VALID_POLICY).expect("the policy is written");
	let mut file: ComposeFile = parse_str(yaml).expect("the project parses");
	crate::compose::normalize_default_network(&mut file);
	crate::compose::ingress::add_ingress(&mut file, dir.path()).expect("the filter is generated");
	file.services["app-ingress"].clone()
}

/// A declaration of `app` with the memory limit `mem_limit`.
fn with_mem_limit(mem_limit: &str) -> String {
	project(&format!(
		"policy: ./ingress.policy\nport: 3000\npublish: \"127.0.0.1:8080\"\nmem_limit: \"{mem_limit}\""
	))
}

/// A declaration of `app` with the CPU count `cpus`.
fn with_cpus(cpus: &str) -> String {
	project(&format!(
		"policy: ./ingress.policy\nport: 3000\npublish: \"127.0.0.1:8080\"\ncpus: \"{cpus}\""
	))
}

#[test]
fn a_negative_memory_limit_is_refused_because_it_would_mean_no_limit() {
	for text in ["-1", "-1m", "-0"] {
		let error = error_of(&with_mem_limit(text));
		assert!(
			error.contains(&format!(
				"mem_limit \"{text}\" is not a valid memory amount"
			)),
			"{error}"
		);
	}
}

#[test]
fn a_memory_limit_that_rounds_to_zero_bytes_is_refused() {
	for text in ["0.4b", "0k"] {
		let error = error_of(&with_mem_limit(text));
		assert!(
			error.contains(&format!(
				"mem_limit \"{text}\" is not a valid memory amount"
			)),
			"{error}"
		);
	}
}

#[test]
fn a_memory_limit_that_does_not_fit_the_byte_count_is_refused() {
	let error = error_of(&with_mem_limit("9223372036854775807b"));
	assert!(
		error.contains("mem_limit \"9223372036854775807b\" is not a valid memory amount"),
		"{error}"
	);
}

#[test]
fn a_memory_limit_written_as_the_number_minus_one_does_not_load() {
	let yaml =
		project("policy: ./ingress.policy\nport: 3000\npublish: \"127.0.0.1:8080\"\nmem_limit: -1");
	assert!(parse_str(&yaml).is_err(), "the number must not load");
}

#[test]
fn a_negative_or_zero_or_not_finite_cpu_count_is_refused() {
	for text in ["-1", "-0.5", "0.0", "NaN", "inf"] {
		let error = error_of(&with_cpus(text));
		assert!(
			error.contains(&format!("cpus \"{text}\" is not a valid CPU count")),
			"{error}"
		);
	}
}

#[test]
fn a_cpu_count_below_one_hundredth_of_a_cpu_is_refused() {
	for text in ["1e-9", "0.009"] {
		let error = error_of(&with_cpus(text));
		assert!(
			error.contains(&format!("cpus \"{text}\" is not a valid CPU count")),
			"{error}"
		);
	}
}

#[test]
fn a_cpu_count_of_one_hundredth_of_a_cpu_is_accepted() {
	accepts(&with_cpus("0.01"));
	assert_eq!(filter_of(&with_cpus("0.01")).cpus.as_deref(), Some("0.01"));
}

#[test]
fn a_pids_limit_is_not_a_key_of_the_declaration_and_the_filter_keeps_its_own() {
	let inside =
		project("policy: ./ingress.policy\nport: 3000\npublish: \"127.0.0.1:8080\"\npids_limit: 0");
	assert!(parse_str(&inside).is_err(), "the key must not load");
	for value in ["0", "-1"] {
		let yaml = with_service_keys(&format!("    pids_limit: {value}\n"));
		accepts(&yaml);
		assert_eq!(filter_of(&yaml).pids_limit, Some(64));
	}
}

#[test]
fn a_ulimit_is_not_a_key_of_the_declaration_and_the_filter_carries_none() {
	let inside = project(
		"policy: ./ingress.policy\nport: 3000\npublish: \"127.0.0.1:8080\"\nulimits:\n  nproc: 0",
	);
	assert!(parse_str(&inside).is_err(), "the key must not load");
	let yaml = with_service_keys("    ulimits:\n      nproc: 0\n");
	accepts(&yaml);
	assert!(filter_of(&yaml).ulimits.is_empty());
}

#[test]
fn a_shm_size_is_not_a_key_of_the_declaration_and_the_filter_carries_none() {
	let inside = project(
		"policy: ./ingress.policy\nport: 3000\npublish: \"127.0.0.1:8080\"\nshm_size: \"0\"",
	);
	assert!(parse_str(&inside).is_err(), "the key must not load");
	let yaml = with_service_keys("    shm_size: \"0\"\n");
	accepts(&yaml);
	assert!(filter_of(&yaml).shm_size.is_none());
}

#[test]
fn a_tmpfs_size_is_not_a_key_of_the_declaration_and_the_filter_carries_none() {
	let inside = project(
		"policy: ./ingress.policy\nport: 3000\npublish: \"127.0.0.1:8080\"\ntmpfs: /run:size=0",
	);
	assert!(parse_str(&inside).is_err(), "the key must not load");
	let yaml = with_service_keys("    tmpfs: /run:size=0\n");
	accepts(&yaml);
	assert!(!format!("{:?}", filter_of(&yaml).tmpfs).contains("size=0"));
}

#[test]
fn a_zoned_wildcard_port_of_another_service_clashes_with_a_loopback_publish() {
	let error = error_of(&web_ports_beside_app("127.0.0.1:8080", "[::%eth0]:8080:80"));
	assert!(
		error.contains(
			"service 'web' ports: host port 8080 is already used by service 'app' x-podup-ingress: publish 127.0.0.1:8080"
		),
		"{error}"
	);
}

#[test]
fn a_one_byte_mem_limit_on_the_filter_is_accepted_because_podup_knows_no_minimum() {
	// Ordinary services take `1b` as well: the engine's own minimum is not
	// known to podup, so the value passes here and is left to the engine.
	accepts(&project(
		"policy: ./ingress.policy\nport: 3000\npublish: \"127.0.0.1:8080\"\nmem_limit: 1b",
	));
}
