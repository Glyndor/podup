use super::super::exit_status::{command_failure_exit_code, error_message};

#[test]
fn not_found_maps_to_127() {
	assert_eq!(
		command_failure_exit_code(
			"podman error: crun: executable file `foo` not found in $PATH: \
			 No such file or directory: OCI runtime command not found error"
		),
		127
	);
	assert_eq!(
		command_failure_exit_code("OCI runtime error: ...: no such file or directory"),
		127
	);
}

#[test]
fn not_executable_maps_to_126() {
	assert_eq!(
		command_failure_exit_code("OCI runtime error: permission denied"),
		126
	);
	assert_eq!(command_failure_exit_code("exec format error"), 126);
}

#[test]
fn unrelated_errors_map_to_1() {
	assert_eq!(command_failure_exit_code("some other failure"), 1);
	assert_eq!(command_failure_exit_code("container is restarting"), 1);
}

/// An engine's error text can carry escape bytes, from the image's own output.
/// The message that reaches the terminal carries them as text, not as bytes.
#[test]
fn an_engine_message_cannot_write_a_control_sequence() {
	let e = podup::ComposeError::ExecFailed("\u{1b}[2J\u{9b}31m\u{7}".to_string());
	let message = error_message(&e);
	assert!(
		!message.contains(['\u{1b}', '\u{9b}', '\u{7}']),
		"a control character reached the message: {message:?}"
	);
	assert!(
		message.starts_with("exec failed: "),
		"the error keeps its text: {message:?}"
	);
}

/// A message of printable ASCII is printed as it is: escaping leaves it alone.
#[test]
fn an_ordinary_message_is_printed_unchanged() {
	let e = podup::ComposeError::ExecFailed("the container exited".to_string());
	assert_eq!(error_message(&e), "exec failed: the container exited");
}

/// A zero-width joiner, as in an emoji sequence, is a format character that the
/// message escapes with the other bidirectional and zero-width ones, so the
/// text shows as an escape rather than as the joined glyph.
#[test]
fn a_zero_width_joiner_in_an_engine_message_is_shown_escaped() {
	let e = podup::ComposeError::ExecFailed("family\u{200d}name".to_string());
	assert_eq!(error_message(&e), "exec failed: family\\u{200d}name");
}
