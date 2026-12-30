//! Unit tests for `socket_error`: the message an operator sees when the Podman
//! socket or pipe cannot be opened has to name the path, tell the failures
//! apart, and point at the fix that applies to each (#1146).
#[cfg(unix)]
use super::socket_error;
use super::{configured_setting, machine_error, Endpoint, ERROR_PIPE_BUSY};
use std::io::{Error, ErrorKind};

/// The machine advice for `kind` on the given endpoint. Both systems are
/// tested on every host: the endpoint is a parameter, not a `cfg`.
fn machine_msg(
	endpoint: Endpoint,
	kind: ErrorKind,
	setting: Option<(&'static str, String)>,
) -> String {
	let path = match endpoint {
		Endpoint::NamedPipe => "//./pipe/podman-dev",
		Endpoint::Socket => "/var/run/podman/podman.sock",
	};
	machine_error(path, Error::from(kind), setting, endpoint).to_string()
}

/// The operator's report (#1146): `podman socket connection error: No such
/// file or directory (os error 2)`: no path, no way to tell "it is not there"
/// from "I cannot open it", nothing to act on. Everything needed was already in
/// hand one call earlier.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn a_missing_socket_names_the_path_and_the_fix() {
	let e = socket_error(
		"/run/user/1000/podman/podman.sock",
		std::io::Error::from(std::io::ErrorKind::NotFound),
	);
	let msg = e.to_string();
	assert!(msg.contains("/run/user/1000/podman/podman.sock"), "{msg}");
	assert!(
		msg.contains("systemctl --user enable --now podman.socket"),
		"{msg}"
	);
	assert!(msg.contains("XDG_RUNTIME_DIR"), "{msg}");
}

/// A socket that exists but cannot be opened is a different problem with a
/// different fix, and the old message could not tell them apart.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn a_denied_socket_says_so_rather_than_suggesting_enabling_it() {
	let e = socket_error(
		"/tmp/s.sock",
		std::io::Error::from(std::io::ErrorKind::PermissionDenied),
	);
	let msg = e.to_string();
	assert!(msg.contains("/tmp/s.sock"), "{msg}");
	assert!(msg.contains("cannot be opened"), "{msg}");
	assert!(
		!msg.contains("enable --now"),
		"enabling the socket does not fix a permission problem: {msg}"
	);
}

/// The io::ErrorKind must survive, since it is what distinguishes the two.
#[cfg(unix)]
#[test]
fn the_error_kind_is_preserved() {
	let e = socket_error("/x", std::io::Error::from(std::io::ErrorKind::NotFound));
	assert!(
		matches!(&e, crate::connection::libpod::client::PodmanError::Connect(io) if io.kind() == std::io::ErrorKind::NotFound)
	);
}

/// A pipe that is not there names the pipe and says that Podman is not
/// running, with the commands that start it or create a machine.
#[test]
fn a_missing_pipe_says_podman_is_not_running() {
	let msg = machine_msg(Endpoint::NamedPipe, ErrorKind::NotFound, None);
	assert!(msg.contains("//./pipe/podman-dev"), "{msg}");
	assert!(msg.contains("Podman is not running"), "{msg}");
	assert!(msg.contains("podman machine start"), "{msg}");
	assert!(msg.contains("podman machine init"), "{msg}");
	assert!(!msg.contains("systemctl"), "{msg}");
}

/// On macOS a missing socket gets the same machine advice as a missing pipe.
#[test]
fn a_missing_socket_on_macos_says_podman_is_not_running() {
	let msg = machine_msg(Endpoint::Socket, ErrorKind::NotFound, None);
	assert!(msg.contains("/var/run/podman/podman.sock"), "{msg}");
	assert!(msg.contains("Podman is not running"), "{msg}");
	assert!(msg.contains("podman machine start"), "{msg}");
	assert!(!msg.contains("systemctl"), "{msg}");
}

/// With a setting that chose the pipe, the setting and its value come first,
/// because that is the first thing to check.
#[test]
fn a_missing_pipe_named_by_a_setting_names_the_setting() {
	let msg = machine_msg(
		Endpoint::NamedPipe,
		ErrorKind::NotFound,
		Some(("PODMAN_SOCKET", "npipe:////./pipe/podman-dev".to_string())),
	);
	assert!(
		msg.contains("PODMAN_SOCKET is set to \"npipe:////./pipe/podman-dev\""),
		"{msg}"
	);
	assert!(msg.contains("podman machine start"), "{msg}");
}

/// A pipe that belongs to someone else is not a stopped machine.
#[test]
fn a_denied_pipe_says_who_owns_it() {
	let msg = machine_msg(Endpoint::NamedPipe, ErrorKind::PermissionDenied, None);
	assert!(
		msg.contains("belongs to another user or to an elevated process"),
		"{msg}"
	);
	assert!(!msg.contains("podman machine start"), "{msg}");
}

/// A socket on macOS that the caller may not open gets the socket sentence,
/// not the Windows one about elevated processes.
#[test]
fn a_denied_socket_on_macos_says_it_cannot_be_opened() {
	let msg = machine_msg(Endpoint::Socket, ErrorKind::PermissionDenied, None);
	assert!(msg.contains("cannot be opened"), "{msg}");
	assert!(!msg.contains("elevated process"), "{msg}");
	assert!(!msg.contains("podman machine start"), "{msg}");
}

/// A busy pipe after the retries means the machine is not answering.
#[test]
fn a_busy_pipe_says_the_machine_is_not_answering() {
	let msg = machine_error(
		"//./pipe/podman-dev",
		Error::from_raw_os_error(ERROR_PIPE_BUSY),
		None,
		Endpoint::NamedPipe,
	)
	.to_string();
	assert!(msg.contains("not answering"), "{msg}");
	assert!(msg.contains("podman machine stop"), "{msg}");
}

/// A busy pipe that stays busy after stop and start names the WSL step, and the
/// warning that `wsl --shutdown` stops every distribution.
#[test]
fn a_busy_pipe_names_the_wsl_step_and_the_other_distributions() {
	let msg = machine_error(
		"//./pipe/podman-dev",
		Error::from_raw_os_error(ERROR_PIPE_BUSY),
		None,
		Endpoint::NamedPipe,
	)
	.to_string();
	assert!(msg.contains("runs on WSL"), "{msg}");
	assert!(msg.contains("`wsl --shutdown`"), "{msg}");
	assert!(
		msg.contains("`wsl --shutdown` stops every WSL distribution, not only this machine"),
		"{msg}"
	);
}

/// The steps come in the order that recovers the connection: stop, start, and
/// only then the WSL shutdown between the stop and the final start.
#[test]
fn a_busy_pipe_gives_the_steps_in_order() {
	let msg = machine_error(
		"//./pipe/podman-dev",
		Error::from_raw_os_error(ERROR_PIPE_BUSY),
		None,
		Endpoint::NamedPipe,
	)
	.to_string();
	let at = |needle: &str| {
		msg.find(needle)
			.unwrap_or_else(|| panic!("{needle} in {msg}"))
	};
	let first_stop = at("try `podman machine stop` and then `podman machine start`");
	let second_stop = at("`podman machine stop`, `wsl --shutdown`");
	let wsl = at("`wsl --shutdown`, `podman machine start`");
	let warning = at("stops every WSL distribution");
	assert!(first_stop < second_stop, "{msg}");
	assert!(second_stop < wsl, "{msg}");
	assert!(wsl < warning, "{msg}");
}

/// Raw 231 is ERROR_PIPE_BUSY only for a pipe. On macOS the same number is
/// some other error, so a socket never gets the busy advice.
#[test]
fn raw_231_on_a_macos_socket_is_not_a_busy_pipe() {
	let msg = machine_error(
		"/var/run/podman/podman.sock",
		Error::from_raw_os_error(ERROR_PIPE_BUSY),
		None,
		Endpoint::Socket,
	)
	.to_string();
	assert!(!msg.contains("not answering"), "{msg}");
	assert!(!msg.contains("podman machine stop"), "{msg}");
}

/// A kind with no advice adds nothing beyond the path and the system text,
/// on either endpoint.
#[test]
fn an_other_error_adds_no_advice_on_either_endpoint() {
	for endpoint in [Endpoint::NamedPipe, Endpoint::Socket] {
		let msg = machine_msg(endpoint, ErrorKind::TimedOut, None);
		assert!(!msg.contains("podman machine"), "{msg}");
		assert!(!msg.contains("not answering"), "{msg}");
	}
}

/// The machine advice keeps the kind, which is what tells the cases apart.
#[test]
fn the_machine_advice_keeps_the_error_kind() {
	let e = machine_error(
		"//./pipe/x",
		Error::from(ErrorKind::NotFound),
		None,
		Endpoint::NamedPipe,
	);
	assert!(
		matches!(&e, crate::connection::libpod::client::PodmanError::Connect(io) if io.kind() == ErrorKind::NotFound)
	);
}

/// The setting is named only when its value is the path that was opened, with
/// `npipe://` stripped as the connection strips it.
#[test]
fn a_setting_is_named_only_when_it_chose_the_path() {
	assert_eq!(
		configured_setting(
			"//./pipe/podman-dev",
			Some("npipe:////./pipe/podman-dev"),
			None
		),
		Some(("PODMAN_SOCKET", "npipe:////./pipe/podman-dev".to_string()))
	);
	assert_eq!(
		configured_setting(
			"//./pipe/podman-dev",
			None,
			Some("npipe:////./pipe/podman-dev")
		),
		Some(("DOCKER_HOST", "npipe:////./pipe/podman-dev".to_string()))
	);
	assert_eq!(
		configured_setting("//./pipe/podman-dev", Some("npipe:////./pipe/other"), None),
		None
	);
	assert_eq!(
		configured_setting("//./pipe/podman-dev", Some("  "), None),
		None
	);
}

/// The Linux text names the socket and the systemctl command, and never the
/// machine commands: the machine text is for Windows and macOS only.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn the_linux_text_does_not_mention_the_machine() {
	let msg = socket_error("/x", Error::from(ErrorKind::NotFound)).to_string();
	assert!(
		msg.contains("systemctl --user enable --now podman.socket"),
		"{msg}"
	);
	assert!(!msg.contains("podman machine"), "{msg}");
}

/// The Windows entry point (#2833): a stopped machine names the pipe that was
/// opened and says how to start it, where the raw system text named nothing.
#[cfg(windows)]
#[test]
fn a_stopped_machine_on_windows_names_the_pipe_and_the_start_command() {
	let msg = super::socket_error(
		"//./pipe/podman-machine-default",
		Error::from(ErrorKind::NotFound),
	)
	.to_string();
	assert!(msg.contains("//./pipe/podman-machine-default"), "{msg}");
	assert!(msg.contains("podman machine start"), "{msg}");
	assert!(!msg.contains("systemctl"), "{msg}");
}

/// On macOS the socket is named with `unix://` in DOCKER_HOST; the setting
/// that chose the path is still found and named with its own value.
#[test]
fn a_unix_docker_host_that_chose_the_socket_is_named() {
	assert_eq!(
		configured_setting(
			"/var/run/podman/podman.sock",
			None,
			Some("unix:///var/run/podman/podman.sock"),
		),
		Some((
			"DOCKER_HOST",
			"unix:///var/run/podman/podman.sock".to_string()
		))
	);
}

/// A missing macOS socket that DOCKER_HOST chose names the setting, and gives
/// the machine advice, never the Linux systemctl one.
#[test]
fn a_missing_socket_named_by_a_unix_docker_host_names_the_setting() {
	let msg = machine_msg(
		Endpoint::Socket,
		ErrorKind::NotFound,
		Some((
			"DOCKER_HOST",
			"unix:///var/run/podman/podman.sock".to_string(),
		)),
	);
	assert!(
		msg.contains("DOCKER_HOST is set to \"unix:///var/run/podman/podman.sock\""),
		"{msg}"
	);
	assert!(msg.contains("podman machine start"), "{msg}");
	assert!(!msg.contains("systemctl"), "{msg}");
}
