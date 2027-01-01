//! Docker Compose variable substitution.
//!
//! Applies `${VAR}` / `$VAR` substitution to individual scalar values of a
//! parsed compose document (compose-spec value-level interpolation).
//! Handles all compose-spec modifier forms: `:-`, `-`, `:+`, `+`, `:?`, `?`.

mod file_values;
mod parse;

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::Path;

use crate::error::{ComposeError, Result};

pub use file_values::dotenv_layer;
use parse::{collect_var_name, is_var_start, parse_braced_var, resolve_modifier};

// ---------------------------------------------------------------------------
// Warning emission
// ---------------------------------------------------------------------------
//
// An unset variable referenced in a compose file is reported once via
// `tracing::warn!` before it defaults to the empty string, matching docker
// compose v2 so a config typo does not pass silently. The compose document
// is interpolated more than once per command (once during the parse into the
// typed `ComposeFile`, again by the raw nested-key diagnostic, which needs the
// interpolated shape to detect keys the typed model drops), so the warning
// must be silenced in the diagnostic pass. The flag below does that: the
// diagnostic call site holds a [`warnings::Guard`] for the duration of its
// pass, and [`substitute_depth`] honours the flag before emitting.
//
// Within one parse pass, the same variable referenced more than once in the
// same input is reported once: a missing `FOO` is one piece of information,
// not three, and the operator only needs to know that `FOO` is unset, not
// how many scalars referenced it. The dedup is bounded to a single pass
// (`HashSet<String>` is owned by `interpolate_scalar` and threaded through
// nested modifier interpolation), so two different passes still each get a
// chance to warn if both run with the flag enabled.

thread_local! {
	static WARN_ENABLED: Cell<bool> = const { Cell::new(true) };
}

#[doc(hidden)]
pub mod names;
pub(crate) mod project_budget;
pub(crate) mod project_name;
pub(crate) mod warnings {
	use super::WARN_ENABLED;

	/// Whether warnings are emitted right now.
	///
	/// The raw nested-key diagnostic re-interpolates a document it has already
	/// parsed, so it silences the warnings of that second pass. A warning that
	/// is not about an unset variable (the one about a key that looks like it
	/// wants to be interpolated) asks the same question before it speaks.
	pub(crate) fn enabled() -> bool {
		WARN_ENABLED.with(|c| c.get())
	}

	/// RAII handle that sets the substitute-warn flag for its scope.
	///
	/// Constructed with the desired value (`true` to enable, `false` to
	/// silence), it stores the previous value and restores it on drop so
	/// nested guards and panic paths unwind cleanly. Used by the raw
	/// nested-key diagnostic to suppress unset-variable warnings: that pass
	/// exists to diff unknown keys in option blocks, not to emit warnings
	/// the parse pass already emitted.
	pub(crate) struct Guard {
		prev: bool,
	}

	impl Guard {
		pub(crate) fn new(enabled: bool) -> Self {
			let prev = WARN_ENABLED.with(|c| c.replace(enabled));
			Guard { prev }
		}
	}

	impl Drop for Guard {
		fn drop(&mut self) {
			WARN_ENABLED.with(|c| c.set(self.prev));
		}
	}
}

/// Maximum nesting depth for interpolated default/alternate values
/// (`${A:-${A:-…}}`). Real compose files nest a handful of levels at most; this
/// cap turns a pathological chain into a clean error instead of a stack overflow.
const MAX_INTERP_DEPTH: usize = 64;

/// Upper bound on the cumulative size of the output of a single [`substitute`]
/// pass. The output grows by `count(refs_in_input) × len(value_of_VAR)`, with
/// no natural ceiling: a few hundred kilobytes of input where one variable
/// repeats many times reaches gigabytes before anything else has a chance to
/// fire (#1738). The bound is checked as `out` grows (before each `push_str`)
/// so the refusal happens before the offending allocation, and the message
/// names the variable and the size so a legitimate large payload (a long
/// secret, a multi-line config blob) can be told apart from a hostile one.
const MAX_INTERP_OUTPUT_BYTES: usize = 4 * 1024 * 1024;

/// Upper bound on the total interpolated output of one document.
///
/// [`MAX_INTERP_OUTPUT_BYTES`] bounds a single scalar, which is the wrong
/// unit on its own: repetition split across scalars is unbounded while every
/// individual substitution stays legal. Measured on the tree before this
/// bound existed, with a 1 MiB `.env` value and one service whose
/// environment carries N entries all reading it: 256 entries reached 1.6 GB,
/// 512 reached 3.2 GB, and 1024 aborted at 5.27 GB. No single substitution
/// exceeded 1 MiB, so the per-scalar cap never fired once.
///
/// 16 MiB, the same number the per-file cap already uses, so a reader meets
/// one size rather than two. It was picked by measurement rather than taste:
/// at 64 MiB a document of 64 one-mebibyte entries is accepted and costs
/// 419 MB resident, which is not a bound worth having. At 16 MiB the same
/// shape is refused and a document that is legitimately large, a long secret
/// or a config blob across a handful of services, still parses.
///
/// The per-scalar cap stays as the cheaper first line: it refuses a single
/// runaway value without walking the rest of the document.
pub(crate) const MAX_INTERP_DOCUMENT_BYTES: usize = 16 * 1024 * 1024;

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

/// Substitute all `$VAR` / `${VAR}` references in `input` using `vars`.
///
/// `vars` should contain both the process environment and the `.env` file
/// entries (process environment takes precedence). Each top-level call gets
/// its own dedup set, so a single input with `${X}` three times emits one
/// warning; if a caller wants to share a dedup set across many inputs (so a
/// `${X}` referenced once in input A and twice in input B yields one
/// warning, not two), use `substitute_budgeted` and pass the same set
/// to every call.
pub fn substitute(input: &str, vars: &HashMap<String, String>) -> Result<String> {
	let mut spent = 0usize;
	let mut warned = HashSet::new();
	substitute_depth(input, vars, 0, &mut spent, &mut warned)
}

/// [`substitute`] with a budget that outlives the call, so a caller
/// interpolating many scalars bounds their total rather than each one.
pub(crate) fn substitute_budgeted(
	input: &str,
	vars: &HashMap<String, String>,
	spent: &mut usize,
	warned: &mut HashSet<String>,
) -> Result<String> {
	substitute_depth(input, vars, 0, spent, warned)
}

/// Inner substitution carrying the current nesting `depth` so recursive
/// interpolation of modifier defaults/alternates (`${A:-${B}}`) is bounded.
///
/// `warned` records every variable name that already triggered an
/// unset-variable warning on this pass, so three references to the same
/// missing variable emit one warning rather than three. The set is owned
/// by the top-level [`substitute`] or [`substitute_budgeted`] call and
/// threaded through nested interpolation, so a recursive substitute
/// invoked from a modifier default (`${A:-${B:-default}}`) honours the
/// outer dedup and a `B` referenced in two modifiers warns at most once.
pub(crate) fn substitute_depth(
	input: &str,
	vars: &HashMap<String, String>,
	depth: usize,
	spent: &mut usize,
	warned: &mut HashSet<String>,
) -> Result<String> {
	if depth > MAX_INTERP_DEPTH {
		return Err(ComposeError::InvalidSubstitution(format!(
			"interpolation nesting too deep (more than {MAX_INTERP_DEPTH} levels)"
		)));
	}

	let mut out = String::with_capacity(input.len());
	let mut chars = input.chars().peekable();

	while let Some(ch) = chars.next() {
		if ch != '$' {
			out.push(ch);
			continue;
		}

		match chars.peek() {
			None => {
				out.push('$');
			}
			Some('$') => {
				chars.next();
				out.push('$');
			}
			Some('{') => {
				chars.next();
				let (var, modifier) = match parse_braced_var(&mut chars) {
					Ok(parsed) => parsed,
					// The text of the reference is what Docker Compose names
					// when it refuses one: the text being substituted, which
					// at this level is the whole value and, one level down,
					// the default that carries the reference.
					Err(e) => return Err(with_template(e, input)),
				};
				// The text of the modifier was copied to be parsed, and each level
				// of nesting copies what is inside it again: 64 levels around a
				// 4 MiB text held 545 MiB at once. Charging it to the document
				// budget stops the nesting after a few levels, not after 64.
				charge_document_budget(spent, modifier.text_len(), &var)?;
				let value = resolve_modifier(var.clone(), modifier, vars, depth, spent, warned)?;
				check_output_cap(&out, &value, &var)?;
				check_document_budget(spent, &value, &var)?;
				out.push_str(&value);
			}
			Some(c) if is_var_start(*c) => {
				let var = collect_var_name(&mut chars);
				let value = match names::get(vars, &var, names::IGNORE_CASE) {
					Some(v) => v.clone(),
					None => {
						warn_unset(&var, warned);
						String::new()
					}
				};
				check_output_cap(&out, &value, &var)?;
				check_document_budget(spent, &value, &var)?;
				out.push_str(&value);
			}
			Some(_) => {
				out.push('$');
			}
		}
	}

	Ok(out)
}

/// Emit one warning per unique unset variable name during this pass, gated by
/// the global [`WARN_ENABLED`] flag the raw nested-key diagnostic toggles for
/// its scope. Both emitters (`${VAR}` via [`parse::resolve_modifier`] and
/// `$VAR` via [`substitute_depth`]) call through here so dedup and the
/// silencing flag are evaluated in one place.
fn warn_unset(var: &str, warned: &mut HashSet<String>) {
	if !WARN_ENABLED.with(|c| c.get()) {
		return;
	}
	if !warned.insert(var.to_string()) {
		return;
	}
	tracing::warn!(
		"The {} variable is not set. Defaulting to a blank string.",
		crate::error::sanitize_name(var)
	);
}

/// Attach the text of the offending reference to an error that does not carry
/// it yet. An error that already names a reference, as one from a nested
/// expansion does, keeps the text it has.
fn with_template(error: ComposeError, template: &str) -> ComposeError {
	match error {
		ComposeError::InvalidInterpolationFormat {
			path,
			template: text,
		} if text.is_empty() => ComposeError::InvalidInterpolationFormat {
			path,
			template: template.to_string(),
		},
		other => other,
	}
}

/// Refuse a variable expansion that would push the cumulative interpolation
/// output past [`MAX_INTERP_OUTPUT_BYTES`]. Called before the `push_str` so the
/// refusal fires before the offending allocation, with a message naming the
/// variable and the size it had reached.
fn check_document_budget(spent: &mut usize, value: &str, var: &str) -> Result<()> {
	charge_document_budget(spent, value.len(), var)
}

/// [`check_document_budget`] for `len` bytes that are not (yet) a value.
fn charge_document_budget(spent: &mut usize, len: usize, var: &str) -> Result<()> {
	*spent = spent.saturating_add(len);
	if *spent > MAX_INTERP_DOCUMENT_BYTES {
		return Err(ComposeError::InvalidSubstitution(format!(
			"interpolating '{}' pushes this document past {MAX_INTERP_DOCUMENT_BYTES} \
			 bytes of substituted output; at most that much is allowed across the whole \
			 project, the compose files together with every file they include or extend; \
			 the value may repeat across many fields",
			crate::error::sanitize_name(var)
		)));
	}
	Ok(())
}

fn check_output_cap(out: &str, value: &str, var: &str) -> Result<()> {
	let new_len = out.len().saturating_add(value.len());
	if new_len > MAX_INTERP_OUTPUT_BYTES {
		return Err(ComposeError::InvalidSubstitution(format!(
			"variable '{}' would expand to {new_len} bytes of output; at most \
			 {MAX_INTERP_OUTPUT_BYTES} bytes of interpolated output are allowed; the value \
			 may repeat too many times in the document",
			crate::error::sanitize_name(var)
		)));
	}
	Ok(())
}

/// Load a `.env` file from `dir`.
///
/// - Lines starting with `#` are comments and are skipped.
/// - Empty / whitespace-only lines are skipped.
/// - `KEY=VALUE` sets KEY to VALUE; surrounding quotes are stripped and
///   dotenv escapes/inline comments are handled.
/// - A value may refer to the process environment and to earlier keys of the
///   file (`B=${A} World`); a single-quoted value stays literal.
/// - `KEY` without `=` sets KEY to empty string.
/// - Process environment variables take precedence: if a key already exists in
///   the current process env it will *not* be overridden by the `.env` file.
pub fn load_dotenv(dir: &Path) -> HashMap<String, String> {
	let mut map = file_values::default_layer(dir, false).unwrap_or_default();
	// Process environment variables take precedence over the `.env` file.
	map.retain(|key, _| std::env::var(key).is_err());
	map
}

/// The process environment as text. A variable whose name or value is not
/// valid UTF-8 cannot be interpolated into a compose file, so it is left out
/// instead of making `std::env::vars` panic.
fn process_vars() -> HashMap<String, String> {
	text_vars(std::env::vars_os())
}

fn text_vars(env: impl IntoIterator<Item = (OsString, OsString)>) -> HashMap<String, String> {
	env.into_iter()
		.filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
		.collect()
}

/// Build the full variable map: process env + dotenv (process env wins).
pub fn build_vars(dir: &Path) -> HashMap<String, String> {
	vars_from(std::env::vars_os(), load_dotenv(dir), names::IGNORE_CASE)
}

/// The variable map of a process environment and a dotenv layer. A layer name
/// already held by the process is dropped, matched under `ignore_case` (the
/// Windows rule), so the process value wins whatever the spelling in the file.
fn vars_from(
	env: impl IntoIterator<Item = (OsString, OsString)>,
	layer: impl IntoIterator<Item = (String, String)>,
	ignore_case: bool,
) -> HashMap<String, String> {
	let mut vars = text_vars(env);
	for (k, v) in layer {
		if names::get(&vars, &k, ignore_case).is_none() {
			names::put(&mut vars, &k, v, ignore_case);
		}
	}
	project_name::apply(&mut vars);
	vars
}

/// Build vars, layering explicit `--env-file` files over the process environment.
///
/// Compose v2 semantics: when one or more `--env-file` are given they *replace*
/// the default `.env` (which is therefore not loaded), and among several files
/// the **last** one wins. With no explicit files the default `.env` is read, and
/// one with an unterminated quoted value is an error that names the file and the
/// key (a missing `.env` is not, and an unreadable one is an error naming the
/// file). Process env always takes
/// precedence over file values.
///
/// An explicitly-passed `--env-file` that is missing, unreadable, or malformed
/// is a hard error (matching docker compose, which fails on a not-found env
/// file) rather than being silently skipped: a typo'd path must not fall back
/// to process-env/defaults and exit 0.
pub fn build_vars_with_env_files_strict(
	dir: &Path,
	extra: &[String],
) -> Result<HashMap<String, String>> {
	build_vars_with_env_files_inner(dir, extra)
}

/// The first control character in `value` that is never legitimate in an
/// env-file value, or `None` if there is none. Tab, newline and carriage return
/// are allowed: dotenv escapes (`\t`, `\n`, `\r`) and multi-line quoted values
/// produce them legitimately, and post-parse interpolation stores them verbatim
/// as scalar data. Everything else in the C0/C1 ranges (NUL, ESC, …) is
/// rejected. Pure so it is unit-tested.
fn first_disallowed_control_char(value: &str) -> Option<char> {
	value
		.chars()
		.find(|&c| c.is_control() && !matches!(c, '\t' | '\n' | '\r'))
}

fn build_vars_with_env_files_inner(
	dir: &Path,
	extra: &[String],
) -> Result<HashMap<String, String>> {
	// Explicit `--env-file`s replace `.env`; a later file overrides an earlier one.
	// With none, the default `.env` is read and a malformed one is an error.
	let file_vars = dotenv_layer(dir, extra)?;

	// Process env wins over every file value.
	Ok(vars_from(
		std::env::vars_os(),
		file_vars,
		names::IGNORE_CASE,
	))
}

// ---------------------------------------------------------------------------
// Unit tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests;
