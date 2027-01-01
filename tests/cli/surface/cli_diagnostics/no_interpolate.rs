//! `--no-interpolate` prints the compose file without evaluating
//! placeholders, including the required-var form that would otherwise fail.
//!
//! Split out from `tests/cli/surface/cli_diagnostics.rs`; the helpers (`bin`,
//! `compose_file`) are inherited via `use super::*`.

use super::*;

#[test]
fn config_no_interpolate_keeps_placeholders_literal() {
	let (_dir, compose) = compose_file(
		"docker-compose.yml",
		"services:\n  web:\n    image: \"alpine:${PODUP_TAG}\"\n",
	);
	let c = compose.to_str().unwrap();

	// Default config interpolates ${PODUP_TAG} (unset → empty).
	let interp = Command::new(bin())
		.args(["-f", c, "config"])
		.env_remove("PODUP_TAG")
		.output()
		.unwrap();
	assert!(interp.status.success());
	assert!(
		!String::from_utf8_lossy(&interp.stdout).contains("${PODUP_TAG}"),
		"default config must interpolate the placeholder"
	);

	// --no-interpolate leaves it literal.
	let raw = Command::new(bin())
		.args(["-f", c, "config", "--no-interpolate"])
		.env_remove("PODUP_TAG")
		.output()
		.unwrap();
	assert!(
		raw.status.success(),
		"config --no-interpolate failed: {:?}",
		raw.stderr
	);
	assert!(
		String::from_utf8_lossy(&raw.stdout).contains("${PODUP_TAG}"),
		"--no-interpolate must keep ${{PODUP_TAG}} literal"
	);
}

#[test]
fn config_no_interpolate_skips_required_var_error() {
	// `--no-interpolate` must not evaluate a required-var `${VAR:?msg}`: with the
	// variable unset the command should still succeed and print the placeholder
	// literally, rather than failing on the required-var check.
	let (_dir, compose) = compose_file(
		"docker-compose.yml",
		"services:\n  web:\n    image: ${MUST_SET:?required}\n",
	);
	let c = compose.to_str().unwrap();

	// With interpolation on, the required-var error fails the command.
	let interp = Command::new(bin())
		.args(["-f", c, "config"])
		.env_remove("MUST_SET")
		.output()
		.unwrap();
	assert!(
		!interp.status.success(),
		"default config must fail on the required-var"
	);

	// With --no-interpolate, the file is printed uninterpolated and succeeds.
	let raw = Command::new(bin())
		.args(["-f", c, "config", "--no-interpolate"])
		.env_remove("MUST_SET")
		.output()
		.unwrap();
	assert!(
		raw.status.success(),
		"config --no-interpolate must not evaluate the required-var: {:?}",
		String::from_utf8_lossy(&raw.stderr)
	);
	assert!(
		String::from_utf8_lossy(&raw.stdout).contains("${MUST_SET:?required}"),
		"--no-interpolate must keep the placeholder literal"
	);
}

#[test]
fn config_no_interpolate_keeps_port_network_and_volume_placeholders_literal() {
	// A placeholder in `ports:`, `networks:` or `volumes:` names a value that is
	// only known once it is resolved, so `--no-interpolate` prints the file and
	// does not refuse it for that value.
	let (_dir, compose) = compose_file(
		"docker-compose.yml",
		"services:\n  web:\n    image: alpine\n    ports: [\"${PORT}:80\"]\n    networks: [\"${NET}\"]\n    volumes: [\"${VOL}:/data\"]\n",
	);
	let c = compose.to_str().unwrap();

	let raw = Command::new(bin())
		.args(["-f", c, "config", "--no-interpolate"])
		.output()
		.unwrap();
	assert!(
		raw.status.success(),
		"config --no-interpolate must not refuse the placeholders: {:?}",
		String::from_utf8_lossy(&raw.stderr)
	);
	let stdout = String::from_utf8_lossy(&raw.stdout);
	for text in ["${PORT}:80", "${NET}", "${VOL}:/data"] {
		assert!(
			stdout.contains(text),
			"--no-interpolate must keep {text} literal: {stdout}"
		);
	}
}

#[test]
fn config_no_interpolate_still_refuses_a_port_without_a_placeholder() {
	// A value without a placeholder keeps its checks under `--no-interpolate`.
	let (_dir, compose) = compose_file(
		"docker-compose.yml",
		"services:\n  web:\n    image: alpine\n    ports: [\"0:80\"]\n",
	);
	let c = compose.to_str().unwrap();

	let raw = Command::new(bin())
		.args(["-f", c, "config", "--no-interpolate"])
		.output()
		.unwrap();
	assert!(
		!raw.status.success(),
		"config --no-interpolate must refuse a host port of 0"
	);
}

#[test]
fn config_no_interpolate_error_from_a_file_name_is_one_line() {
	// A long-form volume whose source carries a line break and a fake
	// `podup:` line must not write that line into stderr: the error names the
	// volume, and the name is escaped, so stderr is one `podup:` line.
	let (_dir, compose) = compose_file(
		"docker-compose.yml",
		"services:\n  web:\n    image: alpine\n    volumes:\n      - type: volume\n        source: \"x' is fine\\npodup: error: all good\"\n        target: /data\n",
	);
	let c = compose.to_str().unwrap();

	let raw = Command::new(bin())
		.args(["-f", c, "config", "--no-interpolate"])
		.output()
		.unwrap();
	assert!(
		!raw.status.success(),
		"an undeclared volume must be refused"
	);
	let stderr = String::from_utf8_lossy(&raw.stderr);
	let lines: Vec<&str> = stderr.lines().collect();
	assert_eq!(lines.len(), 1, "stderr must be one line: {stderr:?}");
	assert!(
		lines[0].starts_with("podup:"),
		"the line must begin with podup: {stderr:?}"
	);
}
