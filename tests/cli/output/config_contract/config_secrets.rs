//! `podup config` never prints a secret that a user wrote under a name podup
//! generates for an egress proxy or an ingress filter. Only the rules and the
//! filter podup writes in this load keep their content, with and without
//! `--no-interpolate`, and a printed file loads again to the same bytes.
//! `config` needs no engine, so these run everywhere.

use crate::harness::bin;
use std::path::Path;
use std::process::{Command, Output};
use tempfile::tempdir;

const POLICY: &str = "podup-ingress 1\npublic-host www.example.com\n";

const EGRESS_USER_CONFIG: &str = "services:
  app:
    image: docker.io/library/nginx:1.29
    networks: [inside]
    x-podup-egress: [{host: api.example.com}]
configs:
  egress-app:
    content: token=s3cret
networks:
  inside:
    internal: true
";

const INGRESS_USER_CONFIG: &str = "services:
  app:
    image: docker.io/library/nginx:1.29
    networks: [inside]
    x-podup-ingress:
      policy: ./ingress.policy
      port: 3000
      publish: \"127.0.0.1:8080\"
configs:
  ingress-app:
    content: token=s3cret
networks:
  inside:
    internal: true
";

const EGRESS_GENERATED: &str = "services:
  app:
    image: docker.io/library/nginx:1.29
    networks: [inside]
    x-podup-egress: [{host: api.example.com}]
networks:
  inside:
    internal: true
";

const INGRESS_GENERATED: &str = "services:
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
";

/// Runs `podup config` (with `--no-interpolate` when asked) on `file`, which
/// sits beside the policy file.
fn config_of(file: &Path, proj: &str, no_interpolate: bool) -> Output {
	let mut args = vec!["-f", file.to_str().unwrap(), "-p", proj, "config"];
	if no_interpolate {
		args.push("--no-interpolate");
	}
	Command::new(bin())
		.args(&args)
		.output()
		.expect("run podup config")
}

/// Writes `compose` and the policy beside it and returns the directory and the
/// compose path, which the caller keeps alive while it runs `config`.
fn write_project(compose: &str) -> (tempfile::TempDir, std::path::PathBuf) {
	let dir = tempdir().unwrap();
	let file = dir.path().join("compose.yaml");
	std::fs::write(&file, compose).unwrap();
	std::fs::write(dir.path().join("ingress.policy"), POLICY).unwrap();
	(dir, file)
}

fn project_name(tag: &str) -> String {
	format!("t{}-{tag}", std::process::id())
}

fn assert_no_secret(out: &Output, what: &str) {
	let stdout = String::from_utf8_lossy(&out.stdout);
	let stderr = String::from_utf8_lossy(&out.stderr);
	assert!(!stdout.contains("s3cret"), "{what}: stdout leaks: {stdout}");
	assert!(!stderr.contains("s3cret"), "{what}: stderr leaks: {stderr}");
}

#[test]
fn a_user_config_under_the_egress_name_is_not_printed_with_no_interpolate() {
	let (_dir, file) = write_project(EGRESS_USER_CONFIG);
	let out = config_of(&file, &project_name("secegressni"), true);
	assert!(
		out.status.success(),
		"{}",
		String::from_utf8_lossy(&out.stderr)
	);
	assert_no_secret(&out, "egress, --no-interpolate");
	assert!(String::from_utf8_lossy(&out.stdout).contains("<redacted>"));
}

#[test]
fn a_user_config_under_the_egress_name_is_not_printed_by_plain_config() {
	let (_dir, file) = write_project(EGRESS_USER_CONFIG);
	let out = config_of(&file, &project_name("secegress"), false);
	assert_no_secret(&out, "egress, plain config");
}

#[test]
fn a_user_config_under_the_ingress_name_is_not_printed_with_no_interpolate() {
	let (_dir, file) = write_project(INGRESS_USER_CONFIG);
	let out = config_of(&file, &project_name("secingressni"), true);
	assert!(
		out.status.success(),
		"{}",
		String::from_utf8_lossy(&out.stderr)
	);
	assert_no_secret(&out, "ingress, --no-interpolate");
	assert!(String::from_utf8_lossy(&out.stdout).contains("<redacted>"));
}

#[test]
fn a_user_config_under_the_ingress_name_is_not_printed_by_plain_config() {
	let (_dir, file) = write_project(INGRESS_USER_CONFIG);
	let out = config_of(&file, &project_name("secingress"), false);
	assert_no_secret(&out, "ingress, plain config");
}

#[test]
fn generated_egress_rules_are_printed_by_plain_config() {
	let (_dir, file) = write_project(EGRESS_GENERATED);
	let out = config_of(&file, &project_name("genegress"), false);
	assert!(
		out.status.success(),
		"{}",
		String::from_utf8_lossy(&out.stderr)
	);
	let printed = String::from_utf8_lossy(&out.stdout);
	assert!(printed.contains("podup-egress "), "{printed}");
	assert!(!printed.contains("<redacted>"), "{printed}");
}

#[test]
fn generated_ingress_filter_is_printed_by_plain_config() {
	let (_dir, file) = write_project(INGRESS_GENERATED);
	let out = config_of(&file, &project_name("geningress"), false);
	assert!(
		out.status.success(),
		"{}",
		String::from_utf8_lossy(&out.stderr)
	);
	let printed = String::from_utf8_lossy(&out.stdout);
	assert!(printed.contains("www.example.com"), "{printed}");
	assert!(!printed.contains("<redacted>"), "{printed}");
}

/// The printed egress and ingress files load again by plain `config` and print
/// the same bytes as the first print.
#[test]
fn a_printed_file_with_generated_rules_loads_again_identically() {
	for (compose, tag) in [
		(EGRESS_GENERATED, "reloadegress"),
		(INGRESS_GENERATED, "reloadingress"),
	] {
		let (dir, file) = write_project(compose);
		let proj = project_name(tag);
		let first = config_of(&file, &proj, false);
		assert!(
			first.status.success(),
			"{}",
			String::from_utf8_lossy(&first.stderr)
		);
		let printed = dir.path().join("printed.yaml");
		std::fs::write(&printed, &first.stdout).unwrap();
		let second = config_of(&printed, &proj, false);
		assert!(
			second.status.success(),
			"{}",
			String::from_utf8_lossy(&second.stderr)
		);
		assert_eq!(
			first.stdout, second.stdout,
			"reload must print the same bytes"
		);
	}
}
