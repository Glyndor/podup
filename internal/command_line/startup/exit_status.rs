//! Mapping a failure onto a process exit status, and printing its reason.
//!
//! Split out of `main` because it is a closed responsibility with conventions
//! of its own to hold (docker's 126/127 for a command that cannot be launched,
//! 130 for an interrupt) and because `main` had reached the source line limit.

use super::control_escape::escape_log_controls;

/// Compose input retained until the top-level error is printed.
#[derive(Default)]
pub(crate) struct ErrorContext {
	compose: Option<(podup::compose::types::ComposeFile, String)>,
}

impl ErrorContext {
	/// Preserve the invocation's names before dispatch can filter the model.
	pub(crate) fn set_compose(&mut self, file: &podup::compose::types::ComposeFile, project: &str) {
		self.compose = Some((file.clone(), project.to_string()));
	}
}

/// Map a failed launch onto docker's conventional exit codes by inspecting the
/// OCI/crun error text: a "command not found" failure → 127, a
/// "not executable"/"permission denied"/"exec format error" failure → 126,
/// anything else → 1. Pure string inspection so it is unit-testable.
/// Exit status for an attached `up` ended by a signal: 128 + SIGINT, the shell
/// convention, and what `docker compose up` returns for SIGTERM as well.
pub(crate) const fn interrupt_exit_code() -> i32 {
	130
}

pub(crate) fn command_failure_exit_code(msg: &str) -> i32 {
	let m = msg.to_ascii_lowercase();
	let not_found = m.contains("executable file not found")
		|| m.contains("not found in $path")
		|| (m.contains("oci runtime") && m.contains("no such file"));
	let not_executable = m.contains("exec format error")
		|| m.contains("not executable")
		|| (m.contains("oci runtime") && m.contains("permission denied"));
	if not_found {
		127
	} else if not_executable {
		126
	} else {
		1
	}
}

/// The message of a top-level error, with terminal control characters escaped.
/// The engine's text can carry them, from an image's own error output, and a
/// raw escape byte would reach the terminal as a control sequence. The
/// bidirectional and zero-width characters are escaped as well, as they are in
/// every line podup prints, so the text of an error is not always the text the
/// engine sent.
pub(super) fn error_message(e: &podup::ComposeError) -> String {
	escape_log_controls(&e.to_string()).into_owned()
}

/// The hints printed after a top-level error, with terminal control characters
/// escaped, for the same reason as [`error_message`].
pub(super) fn error_hints(e: &podup::ComposeError, context: &ErrorContext) -> Vec<String> {
	let mut hints = Vec::new();
	if let Some(hint) = context
		.compose
		.as_ref()
		.and_then(|(file, project)| podup::service_hint::hint_for(e, file, project))
	{
		hints.push(escape_log_controls(&hint).into_owned());
	}
	if let Some(hint) = crate::startup::apparmor_hint::hint_for(&e.to_string()) {
		hints.push(escape_log_controls(&hint).into_owned());
	}
	hints
}

/// Print a top-level error to stderr with a colour-aware bold-red `error:` label.
/// anstream strips the styling when stderr is not a terminal or colour is off.
pub(crate) fn print_error(e: &podup::ComposeError, context: &ErrorContext) {
	// A command that failed mid-way may hold a transitional progress line;
	// it belongs above the error, not nowhere.
	podup::ui::progress::flush();
	use std::io::Write;
	let style = podup::ui::error_style();
	let mut err = anstream::stderr();
	let _ = writeln!(
		err,
		"podup: {}error:{} {}",
		style.render(),
		style.render_reset(),
		error_message(e)
	);
	for hint in error_hints(e, context) {
		let _ = writeln!(err, "{hint}");
	}
}
