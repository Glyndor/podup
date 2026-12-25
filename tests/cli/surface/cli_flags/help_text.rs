//! Every flag the command line accepts is named in the help the operator
//! reads.
//!
//! Split out from `tests/cli/surface/cli_flags.rs`; the helpers (`help_of`, `bin`) are
//! inherited via `use super::*`.

use super::*;

#[test]
fn create_exposes_pull_and_no_deps() {
	let h = help_of("create");
	assert!(h.contains("--no-deps"), "create missing --no-deps:\n{h}");
	assert!(h.contains("--pull"), "create missing --pull:\n{h}");
}

#[test]
fn new_command_flags_appear_in_help() {
	assert!(help_of("ls").contains("--filter"));
	let push = help_of("push");
	assert!(push.contains("--quiet"));
	let build = help_of("build");
	assert!(build.contains("--push") && build.contains("--progress"));
	assert!(help_of("run").contains("--label"));
	let events = help_of("events");
	assert!(
		events.contains("--since") && events.contains("--until") && events.contains("--filter")
	);
	assert!(help_of("attach").contains("--index"));
	let logs = help_of("logs");
	assert!(logs.contains("--no-color") && logs.contains("--no-log-prefix"));
	let config = help_of("config");
	for flag in [
		"--volumes",
		"--networks",
		"--images",
		"--profiles",
		"--hash",
		"--no-normalize",
	] {
		assert!(config.contains(flag), "config missing {flag}:\n{config}");
	}
}

#[test]
fn ansi_help_text_clarifies_no_color_override() {
	let out = Command::new(bin()).arg("--help").output().unwrap();
	let stdout = String::from_utf8_lossy(&out.stdout);
	assert!(
		stdout.contains("overrides"),
		"--ansi help should clarify that `always` overrides NO_COLOR:\n{stdout}"
	);
}

/// A compose file with one service and no egress proxy, for the checks that
/// stop before any request is sent.
fn plain_project() -> (tempfile::TempDir, String) {
	let dir = tempfile::tempdir().unwrap();
	let file = dir.path().join("compose.yaml");
	fs::write(&file, "services:\n  web:\n    image: alpine\n").unwrap();
	let path = file.to_str().unwrap().to_string();
	(dir, path)
}

/// `podup -f <file> egress events <rest>`, with no socket given.
fn egress_events(file: &str, rest: &[&str]) -> Output {
	let mut args = vec!["-f", file, "egress", "events"];
	args.extend_from_slice(rest);
	Command::new(bin())
		.args(&args)
		.output()
		.expect("run podup egress events")
}

#[test]
fn egress_alone_prints_its_usage_and_exits_2() {
	let out = Command::new(bin()).arg("egress").output().unwrap();
	assert_eq!(out.status.code(), Some(2));
	let stderr = String::from_utf8_lossy(&out.stderr);
	assert!(stderr.contains("Usage: podup egress"), "{stderr}");
}

#[test]
fn egress_events_help_names_every_option() {
	let out = Command::new(bin())
		.args(["egress", "events", "--help"])
		.output()
		.unwrap();
	assert!(out.status.success());
	let help = String::from_utf8_lossy(&out.stdout);
	for option in [
		"--format <FORMAT>",
		"-f, --follow",
		"-n, --tail <TAIL>",
		"--since <SINCE>",
		"--until <UNTIL>",
		"[SERVICES]...",
		"- table:",
		"- json:",
	] {
		assert!(help.contains(option), "help lacks {option}:\n{help}");
	}
	// Clap wraps the descriptions at the terminal width, so the sentences are
	// compared with their whitespace collapsed.
	let text = help.split_whitespace().collect::<Vec<_>>().join(" ");
	for sentence in [
		"Cannot be combined with --tail",
		"Keep the last N refusals: a non-negative integer, or `all` for every one",
	] {
		assert!(text.contains(sentence), "help lacks {sentence:?}:\n{help}");
	}
}

#[test]
fn events_help_does_not_mention_egress() {
	let help = help_of("events");
	assert!(!help.to_lowercase().contains("egress"), "{help}");
}

#[test]
fn egress_events_refuses_bad_options_as_the_other_commands_do() {
	let (_dir, file) = plain_project();
	let out = egress_events(&file, &["--format", "xml"]);
	assert!(is_clap_value_error(&out), "{out:?}");
	// A negative tail is read as an option, as `logs --tail -1` reads it.
	let out = egress_events(&file, &["--tail", "-1"]);
	assert!(is_clap_usage_error(&out), "{out:?}");
	let out = egress_events(&file, &["--bogus"]);
	assert!(is_clap_usage_error(&out), "{out:?}");
}

#[test]
fn egress_events_refuses_a_tail_that_is_not_a_number_with_podups_own_message() {
	let (_dir, file) = plain_project();
	let out = egress_events(&file, &["--tail", "x"]);
	let stderr = String::from_utf8_lossy(&out.stderr);
	assert_eq!(out.status.code(), Some(1), "{stderr}");
	assert!(stderr.contains("invalid --tail value \"x\""), "{stderr}");
}

#[test]
fn egress_events_takes_its_options_before_and_after_the_services() {
	let (_dir, file) = plain_project();
	for rest in [
		&["web", "--format", "json"][..],
		&["--format", "json", "web"][..],
	] {
		let out = egress_events(&file, rest);
		let stderr = String::from_utf8_lossy(&out.stderr);
		assert_eq!(out.status.code(), Some(1), "{rest:?}: {stderr}");
		assert!(
			stderr.contains("no service declares x-podup-egress"),
			"{rest:?}: {stderr}"
		);
	}
	// An unknown format is refused by the parser in either position, so the
	// option is read wherever it stands. The shape of the output is pinned by
	// the record output tests, since this crate never reaches Podman.
	for rest in [
		&["web", "--format", "xml"][..],
		&["--format", "xml", "web"][..],
	] {
		let out = egress_events(&file, rest);
		assert!(is_clap_value_error(&out), "{rest:?}: {out:?}");
	}
}

#[test]
fn a_negative_since_reaches_podups_own_refusal() {
	let (_dir, file) = plain_project();
	let out = egress_events(&file, &["--since", "-5m"]);
	let stderr = String::from_utf8_lossy(&out.stderr);
	assert_eq!(out.status.code(), Some(1), "{stderr}");
	assert!(stderr.contains("invalid --since value \"-5m\""), "{stderr}");
}

#[test]
fn dry_run_does_not_refuse_egress_events() {
	let (_dir, file) = plain_project();
	let out = Command::new(bin())
		.args(["--dry-run", "-f", file.as_str(), "egress", "events"])
		.output()
		.unwrap();
	let stderr = String::from_utf8_lossy(&out.stderr);
	assert!(!stderr.contains("--dry-run is not supported"), "{stderr}");
	assert!(
		stderr.contains("no service declares x-podup-egress"),
		"{stderr}"
	);
}

#[test]
fn completions_know_egress_and_its_events_subcommand() {
	for shell in ["bash", "zsh", "fish"] {
		let out = Command::new(bin())
			.args(["completions", shell])
			.output()
			.unwrap();
		assert!(out.status.success(), "completions {shell} exits cleanly");
		let script = String::from_utf8_lossy(&out.stdout);
		let known = match shell {
			"bash" => script.contains("podup__subcmd__egress__subcmd__events"),
			"zsh" => script.contains("_podup__subcmd__egress__subcmd__events"),
			_ => script.lines().any(|line| {
				line.contains("__fish_podup_using_subcommand egress")
					&& line.contains(r#"-a "events""#)
			}),
		};
		assert!(known, "the {shell} completion lacks egress events");
		assert!(script.contains("egress"), "{shell} lacks egress");
	}
}
