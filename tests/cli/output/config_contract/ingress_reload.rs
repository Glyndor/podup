//! `podup config` prints a file that holds a generated ingress filter, and
//! that printed file loads again and prints the same bytes. `config` needs no
//! engine, so these run everywhere.

use crate::harness::bin;
use std::process::Command;
use tempfile::tempdir;

const POLICY: &str = "podup-ingress 1\npublic-host www.example.com\n";

/// Write `compose` and the policy beside it, then print the file `config`
/// makes of it and load each printed file again, `loads` times in a row. Returns
/// the text printed by each load, in order.
fn print_chain(compose: &str, loads: usize) -> Vec<String> {
	let dir = tempdir().unwrap();
	let first = dir.path().join("compose.yaml");
	std::fs::write(&first, compose).unwrap();
	std::fs::write(dir.path().join("ingress.policy"), POLICY).unwrap();
	let proj = format!("t{}-ingressreload", std::process::id());

	let mut printed = Vec::new();
	let mut input = first;
	for step in 0..loads {
		let text = config_of(&input, &proj);
		input = dir.path().join(format!("out{step}.yaml"));
		std::fs::write(&input, &text).unwrap();
		printed.push(text);
	}
	printed
}

/// The text `podup config` prints for `file`, which must load.
fn config_of(file: &std::path::Path, proj: &str) -> String {
	let out = Command::new(bin())
		.args(["-f", file.to_str().unwrap(), "-p", proj, "config"])
		.output()
		.expect("run podup config");
	assert!(
		out.status.success(),
		"config of {} must succeed: {}",
		file.display(),
		String::from_utf8_lossy(&out.stderr)
	);
	String::from_utf8_lossy(&out.stdout).into_owned()
}

/// The printed file loads and prints the same bytes on each of three reloads in
/// a row: every print is equal to the one before it.
fn assert_reloads_identically(compose: &str) {
	let printed = print_chain(compose, 4);
	for (reload, pair) in printed.windows(2).enumerate() {
		assert_eq!(
			pair[0],
			pair[1],
			"reload {} must print the same bytes as the file it read",
			reload + 1
		);
	}
}

#[test]
fn two_services_with_both_declarations_on_one_network_load_again_identically() {
	assert_reloads_identically(
		"services:
  app:
    image: docker.io/library/nginx:1.29
    networks: [inside]
    x-podup-egress: [{host: api.example.com}]
    x-podup-ingress:
      policy: ./ingress.policy
      port: 3000
      publish: \"127.0.0.1:8080\"
  web:
    image: docker.io/library/nginx:1.29
    networks: [inside]
    x-podup-egress: [{host: cdn.example.com}]
    x-podup-ingress:
      policy: ./ingress.policy
      port: 3001
      publish: \"127.0.0.1:8081\"
networks:
  inside:
    internal: true
",
	);
}

#[test]
fn a_printed_file_with_an_ingress_filter_loads_again_identically() {
	assert_reloads_identically(
		"services:
  app:
    image: docker.io/library/nginx:1.29
    networks: [inside]
    x-podup-ingress:
      policy: ./ingress.policy
      port: 3000
      publish: \"127.0.0.1:8080\"
networks:
  inside:
    internal: true
",
	);
}

#[test]
fn a_printed_file_with_an_ingress_filter_and_an_egress_proxy_loads_again_identically() {
	assert_reloads_identically(
		"services:
  app:
    image: docker.io/library/nginx:1.29
    networks: [inside]
    x-podup-egress: [{host: api.example.com}]
    x-podup-ingress:
      policy: ./ingress.policy
      port: 3000
      publish: \"127.0.0.1:8080\"
networks:
  inside:
    internal: true
",
	);
}

#[test]
fn a_printed_file_with_an_ingress_filter_and_a_profile_loads_again_identically() {
	assert_reloads_identically(
		"services:
  app:
    image: docker.io/library/nginx:1.29
    networks: [inside]
    x-podup-profile: hardened
    x-podup-ingress:
      policy: ./ingress.policy
      port: 3000
      publish: \"127.0.0.1:8080\"
networks:
  inside:
    internal: true
",
	);
}

#[test]
fn a_printed_file_keeps_the_authors_network_map_depends_on_map_and_second_publisher() {
	assert_reloads_identically(
		"services:
  app:
    image: docker.io/library/nginx:1.29
    networks:
      inside:
        aliases: [api]
    depends_on:
      db:
        condition: service_started
    x-podup-ingress:
      policy: ./ingress.policy
      port: 3000
      publish: \"127.0.0.1:8080\"
  db:
    image: docker.io/library/postgres:17
    networks: [inside]
  web:
    image: docker.io/library/nginx:1.29
    networks: [inside]
    ports: [\"127.0.0.1:9090:80\"]
networks:
  inside:
    internal: true
",
	);
}
