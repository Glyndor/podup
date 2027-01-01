//! `podup config` prints the rules of an egress proxy. A `host:` entry marked
//! `private: true` writes version 2 with the word on its `allow` line, and a
//! `tcp:` entry marked so writes version 3 with the word on its `forward` line.
//! A file without the key prints the same bytes as a file
//! that sets `private: false`. `config` needs no engine, so these run everywhere.

use crate::harness::bin;
use std::process::{Command, Output};
use tempfile::tempdir;

/// Runs `podup config` on a compose file that holds `egress` under the
/// service `app`.
fn config_with(egress: &str, proj: &str) -> Output {
	let dir = tempdir().unwrap();
	let file = dir.path().join("compose.yaml");
	let compose = format!(
		"services:
  app:
    image: docker.io/library/nginx:1.29
    networks: [inside]
    x-podup-egress: [{egress}]
networks:
  inside:
    internal: true
"
	);
	std::fs::write(&file, compose).unwrap();
	Command::new(bin())
		.args(["-f", file.to_str().unwrap(), "-p", proj, "config"])
		.output()
		.expect("run podup config")
}

/// The text `podup config` prints for a file that must load.
fn printed_for(egress: &str, proj: &str) -> String {
	let out = config_with(egress, proj);
	assert!(
		out.status.success(),
		"config must succeed: {}",
		String::from_utf8_lossy(&out.stderr)
	);
	String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn a_private_host_entry_writes_version_two_with_the_allow_word() {
	let printed = printed_for(
		"{host: 10.0.0.5, ports: [8025], private: true}",
		&format!("t{}-egressprivhost", std::process::id()),
	);
	assert!(
		printed.contains("podup-egress 2"),
		"a private host entry stays version 2: {printed}"
	);
	assert!(
		printed.contains("allow 10.0.0.5 8025 private"),
		"the allow line must carry the word: {printed}"
	);
}

#[test]
fn a_private_tcp_entry_prints_version_three_with_the_word_on_its_forward_line() {
	let printed = printed_for(
		"{tcp: \"10.0.0.5:5432\", private: true}",
		&format!("t{}-egressprivtcp", std::process::id()),
	);
	assert!(
		printed.lines().any(|l| l.trim() == "podup-egress 3"),
		"a private tcp entry writes version 3: {printed}"
	);
	let line = printed
		.lines()
		.map(str::trim)
		.find(|l| l.starts_with("forward ") && l.contains("10.0.0.5"))
		.unwrap_or_else(|| panic!("the rules must forward to the target: {printed}"));
	assert!(
		line.ends_with(" private"),
		"the forward line must carry the private word at its end: {line}"
	);
}

#[test]
fn a_file_without_the_key_prints_as_an_explicit_false_and_stays_version_two() {
	let proj = format!("t{}-egressplain", std::process::id());
	let without = printed_for("{tcp: \"203.0.113.7:9000\"}", &proj);
	let explicit = printed_for("{tcp: \"203.0.113.7:9000\", private: false}", &proj);
	assert_eq!(
		without, explicit,
		"a file without the key must print the same bytes as private: false"
	);
	assert!(
		without.contains("podup-egress 2"),
		"a file without the key must keep version 2: {without}"
	);
	assert!(
		!without.contains(" private"),
		"a file without the key must not carry the private word: {without}"
	);
}
