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
fn a_memory_limit_written_as_the_number_minus_one_is_refused_with_the_memory_message() {
	let error = error_of(&project(
		"policy: ./ingress.policy\nport: 3000\npublish: \"127.0.0.1:8080\"\nmem_limit: -1",
	));
	assert!(
		error.contains(
			"service 'app' x-podup-ingress: mem_limit \"-1\" is not a valid memory amount"
		),
		"{error}"
	);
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

/// The declaration of `app` in the fields `fields`, as the project writes it.
fn app_with(fields: &str) -> String {
	format!(
		"services:\n  app:\n    image: x\n    x-podup-ingress:\n      policy: ./ingress.policy\n      port: 3000\n      publish: \"127.0.0.1:8080\"\n{fields}"
	)
}

/// Loads a project whose `app` declares the filter, through the checks and
/// the reader the loader runs, and returns the declaration it reads.
fn loads(yaml: &str) -> crate::compose::types::service::IngressSpec {
	let dir = tempfile::tempdir().expect("a temporary directory");
	std::fs::write(dir.path().join("ingress.policy"), VALID_POLICY).expect("the policy is written");
	let mut file: ComposeFile = parse_str(yaml).expect("the project parses");
	crate::compose::normalize_default_network(&mut file);
	super::validate(&file).unwrap_or_else(|error| panic!("the declaration must pass: {error}"));
	crate::compose::ingress::add_ingress(&mut file, dir.path())
		.unwrap_or_else(|error| panic!("the filter must be added: {error}"));
	file.services["app"]
		.ingress
		.clone()
		.expect("the declaration is read")
}

#[test]
fn a_cpus_number_is_read_as_the_text_an_ordinary_cpus_key_holds() {
	let spec = loads(&app_with("      cpus: 0.5\n"));
	assert_eq!(spec.cpus.as_deref(), Some("0.5"));
	assert_eq!(loads(&app_with("      cpus: \"0.5\"\n")).cpus, spec.cpus);
}

#[test]
fn a_mem_limit_number_is_read_as_text_and_a_quoted_one_is_the_same() {
	let spec = loads(&app_with("      mem_limit: \"256m\"\n"));
	assert_eq!(spec.mem_limit.as_deref(), Some("256m"));
	assert_eq!(
		loads(&app_with("      mem_limit: 512\n"))
			.mem_limit
			.as_deref(),
		Some("512")
	);
}

#[test]
fn a_cpus_number_of_zero_or_below_is_refused_with_the_cpu_message() {
	for value in ["0", "-1", "0.001"] {
		let error = error_of(&app_with(&format!("      cpus: {value}\n")));
		assert!(
			error.contains(&format!(
				"service 'app' x-podup-ingress: cpus \"{value}\" is not a valid CPU count"
			)),
			"{error}"
		);
	}
}

#[test]
fn a_mem_limit_number_of_zero_is_refused_with_the_memory_message() {
	let error = error_of(&app_with("      mem_limit: 0\n"));
	assert!(
		error.contains(
			"service 'app' x-podup-ingress: mem_limit \"0\" is not a valid memory amount"
		),
		"{error}"
	);
}

#[test]
fn a_quoted_port_is_read_as_the_same_port_as_an_unquoted_one() {
	assert_eq!(loads(&app_with("")).port, 3000);
	let quoted = "services:\n  app:\n    image: x\n    x-podup-ingress:\n      policy: ./ingress.policy\n      port: \"3000\"\n      publish: \"127.0.0.1:8080\"\n";
	assert_eq!(loads(quoted).port, 3000);
}

#[test]
fn a_publish_number_is_refused_with_the_publish_message_of_the_service() {
	let yaml = "services:\n  app:\n    image: x\n    x-podup-ingress:\n      policy: ./ingress.policy\n      port: 3000\n      publish: 8080\n";
	let error = error_of(yaml);
	assert!(
		error.contains(&format!("service 'app' x-podup-ingress: {PUBLISH_MESSAGE}")),
		"{error}"
	);
}

#[test]
fn a_quoted_port_above_the_highest_port_number_is_refused_with_the_port_message() {
	let quoted = "services:\n  app:\n    image: x\n    x-podup-ingress:\n      policy: ./ingress.policy\n      port: \"70000\"\n      publish: \"127.0.0.1:8080\"\n";
	// The reader refuses the text before the checks run, so the message is read from the error the parser returns.
	let error = format!("{:?}", parse_str(quoted).expect_err("the port is refused"));
	assert!(
		error.contains("port must be a number from 1 to 65535"),
		"{error}"
	);
}

#[test]
fn a_quoted_port_of_zero_gets_the_refusal_of_the_plain_zero() {
	let quoted = "services:\n  app:\n    image: x\n    x-podup-ingress:\n      policy: ./ingress.policy\n      port: \"0\"\n      publish: \"127.0.0.1:8080\"\n";
	let error = error_of(quoted);
	assert!(error.contains("port must be 1 to 65535"), "{error}");
}

#[test]
fn a_port_with_spaces_around_its_number_is_accepted_as_that_port() {
	let spaced = "services:\n  app:\n    image: x\n    x-podup-ingress:\n      policy: ./ingress.policy\n      port: \" 3000 \"\n      publish: \"127.0.0.1:8080\"\n";
	assert_eq!(loads(spaced).port, 3000);
}

#[test]
fn a_publish_null_is_refused_with_the_publish_message_of_the_service() {
	let yaml = "services:\n  app:\n    image: x\n    x-podup-ingress:\n      policy: ./ingress.policy\n      port: 3000\n      publish:\n";
	let error = error_of(yaml);
	assert!(
		error.contains(&format!("service 'app' x-podup-ingress: {PUBLISH_MESSAGE}")),
		"{error}"
	);
}

#[test]
fn a_cpus_number_of_two_is_read_as_the_text_two() {
	assert_eq!(
		loads(&app_with("      cpus: 2\n")).cpus.as_deref(),
		Some("2")
	);
}

#[test]
fn a_null_mem_limit_and_a_null_cpus_keep_the_defaults_of_an_absent_key() {
	let absent = loads(&app_with(""));
	let null = loads(&app_with("      mem_limit:\n      cpus:\n"));
	assert_eq!(null.mem_limit, absent.mem_limit);
	assert_eq!(null.cpus, absent.cpus);
}

/// A project whose `app` declares the filter with `port: {port}` as written.
fn port_as(port: &str) -> String {
	format!(
		"services:\n  app:\n    image: x\n    x-podup-ingress:\n      policy: ./ingress.policy\n      port: {port}\n      publish: \"127.0.0.1:8080\"\n"
	)
}

#[test]
fn a_quoted_zero_port_is_refused_by_the_range_check() {
	let error = error_of(&port_as("\"0\""));
	assert!(error.contains("port must be 1 to 65535"), "{error}");
}

#[test]
fn a_quoted_port_with_spaces_around_it_is_the_port_it_names() {
	assert_eq!(loads(&port_as("\" 3000 \"")).port, 3000);
}

#[test]
fn the_highest_quoted_port_number_is_read_as_65535() {
	assert_eq!(loads(&port_as("\"65535\"")).port, 65535);
}

#[test]
fn a_quoted_hex_port_is_read_as_the_plain_hex_port_is() {
	assert_eq!(loads(&port_as("0x10")).port, 16);
	assert_eq!(loads(&port_as("\"0x10\"")).port, 16);
}

#[test]
fn a_null_publish_is_refused_with_the_publish_message() {
	let yaml = "services:\n  app:\n    image: x\n    x-podup-ingress:\n      policy: ./ingress.policy\n      port: 3000\n      publish:\n";
	let error = error_of(yaml);
	assert!(error.contains(PUBLISH_MESSAGE), "{error}");
}
