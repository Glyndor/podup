//! The exit code the `audit` subcommand returns: what `--strict` changes and
//! when the gate is allowed to stay green.
//!
//! Split out from `tests/cli/audit/audit_exit_codes.rs` so the parent file stays under
//! the repository line limit; the helpers (`run`, `write_compose`) are
//! inherited via `use super::*`.

use super::*;

// ---------------------------------------------------------------------------
// exit codes
// ---------------------------------------------------------------------------

#[test]
fn audit_exits_zero_with_findings_by_default() {
	// A trivially unhardened service: every check that fires on a bare
	// `image: nginx` will surface. Without `--strict` the exit code must
	// stay 0, the same way `ps` exits 0 on a stopped project, so a CI
	// pipeline that has not opted in sees the report without breaking.
	let path = write_compose("services:\n  web:\n    image: nginx\n    privileged: true\n");
	let p = path.to_str().unwrap();
	let out = run(&["-f", p, "audit"]);
	assert!(
		out.status.success(),
		"`audit` must default to exit 0; got {:?}\nstderr: {}\nstdout: {}",
		out.status.code(),
		String::from_utf8_lossy(&out.stderr),
		String::from_utf8_lossy(&out.stdout),
	);
	// The table is the whole point of the default run; a sweep that emptied
	// the renderer left this test green, so the output is read too.
	let stdout = String::from_utf8_lossy(&out.stdout);
	assert!(
		stdout.contains("SERVICE") && stdout.contains("FINDINGS"),
		"no table header:\n{stdout}"
	);
	assert!(
		stdout.contains("writable_root"),
		"no finding named in the table:\n{stdout}"
	);
	assert!(
		stdout.contains(": writable_root: "),
		"no reason line under the table:\n{stdout}"
	);
}

#[test]
fn audit_strict_exits_one_with_findings() {
	// Same compose file, `--strict` enabled: the same findings should now
	// flip the exit to 1. CI scripts pipe `--strict` into a job's success
	// gate, so this is the property they care about.
	let path = write_compose("services:\n  web:\n    image: nginx\n    privileged: true\n");
	let p = path.to_str().unwrap();
	let out = run(&["-f", p, "audit", "--strict"]);
	assert_eq!(
		out.status.code(),
		Some(1),
		"`--strict` with findings must exit 1; got {:?}\nstderr: {}\nstdout: {}",
		out.status.code(),
		String::from_utf8_lossy(&out.stderr),
		String::from_utf8_lossy(&out.stdout),
	);
}

#[test]
fn audit_strict_exits_zero_when_clean() {
	// A fully hardened service must exit 0 even with `--strict`, otherwise
	// the CI-gate promise is "fail forever" rather than "fail when there
	// is something to fix". The unit suite already pins per-check
	// pass/warn behaviour; this is the CLI-level sum of that.
	let path = write_compose(
		r#"services:
  web:
    image: nginx:1.27@sha256:0e7bb5afc7e5e22ee46c4f2cd4a8b3fa63ad3f5d5e5e5e5e5e5e5e5e5e5e5e5e5e
    read_only: true
    cap_drop: [ALL]
    security_opt: [no-new-privileges:true]
    pids_limit: 200
    mem_limit: 512m
    memswap_limit: 512m
    init: true
    restart: unless-stopped
    cpus: "1"
    healthcheck:
      test: ["CMD", "true"]
      x-podman-on-failure: restart
    userns_mode: auto
    environment:
      - LOG_LEVEL=info
"#,
	);
	let p = path.to_str().unwrap();
	let out = run(&["-f", p, "audit", "--strict"]);
	assert!(
		out.status.success(),
		"`--strict` with no findings must exit 0; got {:?}\nstderr: {}\nstdout: {}",
		out.status.code(),
		String::from_utf8_lossy(&out.stderr),
		String::from_utf8_lossy(&out.stdout),
	);
}

// ---------------------------------------------------------------------------
// --fail-on LEVEL
// ---------------------------------------------------------------------------

/// The hardened fixture from `audit_strict_exits_zero_when_clean`, with the
/// read-only line, the restart line and the environment block swapped in per
/// test. An empty `read_only_line` leaves exactly one gap behind:
/// `writable_root`, medium; an empty `restart_line` leaves `no_restart_policy`,
/// low.
fn hardened_compose(read_only_line: &str, restart_line: &str, environment_block: &str) -> String {
	format!(
		r#"services:
  web:
    image: nginx:1.27@sha256:0e7bb5afc7e5e22ee46c4f2cd4a8b3fa63ad3f5d5e5e5e5e5e5e5e5e5e5e5e5e5e
    {read_only_line}
    cap_drop: [ALL]
    security_opt: [no-new-privileges:true]
    pids_limit: 200
    mem_limit: 512m
    memswap_limit: 512m
    init: true
    {restart_line}
    cpus: "1"
    healthcheck:
      test: ["CMD", "true"]
      x-podman-on-failure: restart
    userns_mode: auto
    {environment_block}
"#
	)
}

#[test]
fn audit_fail_on_exits_one_only_at_or_above_the_level() {
	// The only finding is `no_restart_policy` (low). `--fail-on low` must
	// fire, and `--fail-on medium` must stay silent: the threshold is
	// inclusive from below, so a low finding never reaches a medium gate.
	let body = hardened_compose(
		"read_only: true",
		"",
		"environment:\n      - LOG_LEVEL=info",
	);
	let path = write_compose(&body);
	let p = path.to_str().unwrap();
	let at_low = run(&["-f", p, "audit", "--fail-on", "low"]);
	assert_eq!(
		at_low.status.code(),
		Some(1),
		"`--fail-on low` with a low finding must exit 1; stdout: {}",
		String::from_utf8_lossy(&at_low.stdout),
	);
	let at_medium = run(&["-f", p, "audit", "--fail-on", "medium"]);
	assert_eq!(
		at_medium.status.code(),
		Some(0),
		"`--fail-on medium` with only a low finding must exit 0; stdout: {}",
		String::from_utf8_lossy(&at_medium.stdout),
	);
}

#[test]
fn audit_fail_on_high_ignores_a_medium_finding() {
	// The only finding is `writable_root` (medium). The threshold is
	// inclusive from below, so a medium finding stays under a high gate
	// and the command exits 0.
	let body = hardened_compose(
		"",
		"restart: unless-stopped",
		"environment:\n      - LOG_LEVEL=info",
	);
	let path = write_compose(&body);
	let p = path.to_str().unwrap();
	let at_high = run(&["-f", p, "audit", "--fail-on", "high"]);
	assert_eq!(
		at_high.status.code(),
		Some(0),
		"`--fail-on high` with only a medium finding must exit 0; stdout: {}",
		String::from_utf8_lossy(&at_high.stdout),
	);
	// The fixture really carries that medium finding: the same file at the
	// medium threshold fires, so the exit 0 above is the threshold and not
	// an empty report.
	let at_medium = run(&["-f", p, "audit", "--fail-on", "medium"]);
	assert_eq!(
		at_medium.status.code(),
		Some(1),
		"`--fail-on medium` with a medium finding must exit 1; stdout: {}",
		String::from_utf8_lossy(&at_medium.stdout),
	);
}

#[test]
fn audit_fail_on_checks_the_worst_finding_against_the_level() {
	// A secret in `environment:` is high. `--fail-on high` must fire and
	// `--fail-on critical` must not, since nothing here is critical.
	let body = hardened_compose(
		"read_only: true",
		"restart: unless-stopped",
		"environment:\n      - DB_PASSWORD=hunter2",
	);
	let path = write_compose(&body);
	let p = path.to_str().unwrap();
	let at_high = run(&["-f", p, "audit", "--fail-on", "high"]);
	assert_eq!(
		at_high.status.code(),
		Some(1),
		"`--fail-on high` with a high finding must exit 1; stdout: {}",
		String::from_utf8_lossy(&at_high.stdout),
	);
	let at_critical = run(&["-f", p, "audit", "--fail-on", "critical"]);
	assert_eq!(
		at_critical.status.code(),
		Some(0),
		"`--fail-on critical` with only a high finding must exit 0; stdout: {}",
		String::from_utf8_lossy(&at_critical.stdout),
	);
}

#[test]
fn audit_fail_on_exits_zero_on_a_clean_file() {
	// No finding at all: even the lowest level must not fail the gate.
	let body = hardened_compose(
		"read_only: true",
		"restart: unless-stopped",
		"environment:\n      - LOG_LEVEL=info",
	);
	let path = write_compose(&body);
	let p = path.to_str().unwrap();
	let out = run(&["-f", p, "audit", "--fail-on", "low"]);
	assert_eq!(
		out.status.code(),
		Some(0),
		"a clean file must exit 0 with `--fail-on low`; stdout: {}",
		String::from_utf8_lossy(&out.stdout),
	);
}

#[test]
fn audit_fail_on_rejects_an_unknown_level_with_usage_exit() {
	// clap rejects a value outside the four words before any compose file
	// is read: a usage error, exit 2.
	let body = hardened_compose(
		"read_only: true",
		"",
		"environment:\n      - LOG_LEVEL=info",
	);
	let path = write_compose(&body);
	let p = path.to_str().unwrap();
	let out = run(&["-f", p, "audit", "--fail-on", "nope"]);
	assert_eq!(
		out.status.code(),
		Some(2),
		"an unknown `--fail-on` level must exit 2; stderr: {}",
		String::from_utf8_lossy(&out.stderr),
	);
}

#[test]
fn audit_fail_on_conflicts_with_list_checks() {
	// `--list-checks` reads no compose file, so a gate level makes no sense
	// with it: the conflict is a usage error, exit 2.
	let out = run(&["audit", "--fail-on", "low", "--list-checks"]);
	assert_eq!(
		out.status.code(),
		Some(2),
		"`--fail-on` with `--list-checks` must exit 2; stderr: {}",
		String::from_utf8_lossy(&out.stderr),
	);
}

#[test]
fn audit_strict_and_fail_on_combine_by_either_condition() {
	// The only finding is low. `--strict` alone fires on any finding, so
	// `--strict --fail-on critical` must still exit 1: the two conditions
	// are joined with OR, and `--strict` is not switched off by the level.
	let body = hardened_compose(
		"read_only: true",
		"",
		"environment:\n      - LOG_LEVEL=info",
	);
	let path = write_compose(&body);
	let p = path.to_str().unwrap();
	let out = run(&["-f", p, "audit", "--strict", "--fail-on", "critical"]);
	assert_eq!(
		out.status.code(),
		Some(1),
		"`--strict` with a finding must exit 1 even with `--fail-on critical`; stdout: {}",
		String::from_utf8_lossy(&out.stdout),
	);
}
