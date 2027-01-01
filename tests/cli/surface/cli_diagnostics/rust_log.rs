//! The value of `RUST_LOG` against the two warnings `config` gives for one
//! compose file: an unknown key and a time-based `pull_policy`.
//!
//! The helpers (`bin`, `compose_file`) come from
//! `tests/cli/surface/cli_diagnostics.rs` via `use super::*`.

use super::*;

/// One service with an unsupported key and a time-based pull policy: `config`
/// warns about each from a different module.
const COMPOSE: &str =
	"services:\n  web:\n    image: alpine\n    pull_policy: daily\n    bogus_field: oops\n";
/// The warning from `podup::parsing::compose::diagnostics`.
const UNKNOWN_KEY: &str = "podup: warning: service 'web': unknown key 'bogus_field' is ignored (check for a typo or an unsupported compose feature)\n";
/// The warning from `podup::parsing::compose::resolve::validate`; its
/// `service` field follows the message.
const PULL_POLICY: &str = "podup: warning: pull_policy \"daily\" is treated as \"newer\": podup does not track when an image was last pulled service=web\n";

/// Run `podup config` on `compose` with `RUST_LOG` set to `value`, or removed
/// when `value` is `None`, and return its stderr; the run must succeed and
/// stdout must still carry the YAML.
fn stderr_with(compose: &str, value: Option<&str>) -> String {
	let (_dir, file) = compose_file("compose.yaml", compose);
	let mut command = Command::new(bin());
	command
		.arg("-f")
		.arg(&file)
		.arg("config")
		.env_remove("NO_COLOR");
	match value {
		Some(v) => {
			command.env("RUST_LOG", v);
		}
		None => {
			command.env_remove("RUST_LOG");
		}
	}
	let output = command.output().expect("run podup config");

	assert!(
		output.status.success(),
		"config succeeds with RUST_LOG={value:?}"
	);
	let stdout = String::from_utf8_lossy(&output.stdout);
	assert!(
		stdout.contains("services:"),
		"stdout carries the YAML with RUST_LOG={value:?}; got stdout:\n{stdout}"
	);

	String::from_utf8_lossy(&output.stderr).into_owned()
}

/// With no `RUST_LOG` set, `config` prints both warnings, each on its own
/// line, in the order the parse produced them.
#[test]
fn without_rust_log_both_warnings_show() {
	assert_eq!(
		stderr_with(COMPOSE, None),
		format!("{UNKNOWN_KEY}{PULL_POLICY}"),
		"RUST_LOG=None"
	);
}

/// A directive that turns one module off silences only the warning that
/// module emits, and leaves the other one in place.
#[test]
fn a_directive_silences_one_module() {
	assert_eq!(
		stderr_with(
			COMPOSE,
			Some("warn,podup::parsing::compose::diagnostics=off")
		),
		PULL_POLICY,
		"RUST_LOG=warn,podup::parsing::compose::diagnostics=off"
	);
	assert_eq!(
		stderr_with(COMPOSE, Some("warn,podup::parsing::compose::resolve=off")),
		UNKNOWN_KEY,
		"RUST_LOG=warn,podup::parsing::compose::resolve=off"
	);
}

/// A directive that raises one module above the level of the rest keeps that
/// module's warning and drops the one the rest would have printed.
#[test]
fn a_directive_raises_one_module_above_the_rest() {
	assert_eq!(
		stderr_with(
			COMPOSE,
			Some("error,podup::parsing::compose::resolve::validate=warn")
		),
		PULL_POLICY,
		"RUST_LOG=error,podup::parsing::compose::resolve::validate=warn"
	);
}

/// The most specific directive wins: the shorter `podup::parsing=off` does
/// not silence the module that a longer directive sets back to `warn`.
#[test]
fn the_most_specific_directive_wins() {
	assert_eq!(
		stderr_with(
			COMPOSE,
			Some("podup::parsing=off,podup::parsing::compose::diagnostics=warn")
		),
		UNKNOWN_KEY,
		"RUST_LOG=podup::parsing=off,podup::parsing::compose::diagnostics=warn"
	);
}

/// A value the filter cannot parse falls back to the default level, so both
/// warnings show exactly as they do with no `RUST_LOG` set.
#[test]
fn an_invalid_value_falls_back_to_the_default() {
	for value in ["podup=nope", "warn,podup=nope", "podup = info"] {
		assert_eq!(
			stderr_with(COMPOSE, Some(value)),
			format!("{UNKNOWN_KEY}{PULL_POLICY}"),
			"RUST_LOG={value:?}"
		);
	}
}

/// A level that no warning reaches silences every warning: `podup=off`, a
/// bare `off` and `error` all leave stderr empty.
#[test]
fn off_silences_everything() {
	for value in ["podup=off", "off", "error"] {
		assert_eq!(stderr_with(COMPOSE, Some(value)), "", "RUST_LOG={value:?}");
	}
}

/// An empty `RUST_LOG` filters out every event, so nothing reaches stderr.
#[test]
fn an_empty_value_silences_everything() {
	assert_eq!(stderr_with(COMPOSE, Some("")), "", "RUST_LOG=\"\"");
}

/// A level more verbose than `warn` keeps the warnings: the filter only
/// raises the floor, it does not drop what was already shown.
#[test]
fn a_more_verbose_level_keeps_the_warnings() {
	for value in ["debug", "podup=trace"] {
		assert_eq!(
			stderr_with(COMPOSE, Some(value)),
			format!("{UNKNOWN_KEY}{PULL_POLICY}"),
			"RUST_LOG={value:?}"
		);
	}
}

/// A directive that names a field selects the events that carry it: only the
/// `pull_policy` warning carries a `service` field.
#[test]
fn a_directive_for_a_field_selects_the_events_that_carry_it() {
	assert_eq!(
		stderr_with(COMPOSE, Some("[{service}]=trace")),
		PULL_POLICY,
		"RUST_LOG=[{{service}}]=trace"
	);
}

/// A key that carries control characters reaches the log escaped: the escape
/// sequences are written as text, never as raw bytes that could drive the
/// terminal.
#[test]
fn control_characters_are_escaped_in_the_line() {
	let compose =
		"services:\n  web:\n    image: alpine\n    \"bogus\\u001b[2J\\u0007\\u009b\\r\\n\": oops\n";
	assert_eq!(
		stderr_with(compose, None),
		"podup: warning: service 'web': unknown key 'bogus\\u{1b}[2J\\u{7}\\u{9b}\\r\\n' is ignored (check for a typo or an unsupported compose feature)\n",
		"RUST_LOG=None"
	);
}
