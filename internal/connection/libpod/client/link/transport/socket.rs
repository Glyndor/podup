//! Socket-error mapping for the libpod transport: turn a bare `io::Error` from
//! the underlying connect call into a `PodmanError::Connect` whose message
//! names the socket path and suggests the operator-side fix for the cases that
//! show up in the field (#1146).
//!
//! Split from `mod.rs` so the function and its platform-specific guidance sit
//! next to each other and leave `mod.rs` to focus on the index plus `Client`.

use std::io::ErrorKind;

/// `ERROR_PIPE_BUSY`: every instance of the named pipe is in use. A Windows
/// number: on macOS the same raw code means something else.
const ERROR_PIPE_BUSY: i32 = 231;

/// What the machine advice is about: a Unix socket (macOS) or a named pipe
/// (Windows). They fail differently, so the advice differs.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Endpoint {
	Socket,
	NamedPipe,
}

/// The hint for a socket that exists but cannot be opened. Shared by Linux and
/// macOS, which both reach a socket.
const SOCKET_DENIED_HINT: &str =
	": the socket exists but cannot be opened. Check that it is owned by \
	 the user running podup; a socket created by another account is not \
	 shared";

/// Attach the socket path and a way forward to a connection failure.
///
/// The operator saw `podman socket connection error: No such file or directory
/// (os error 2)`: no path, no distinction between "it is not there" and "I
/// cannot open it", and nothing to do about it. Everything needed was already
/// in hand one call earlier (#1146).
///
/// The path is folded into the `io::Error`'s message rather than into a new
/// error variant so `PodmanError` keeps its shape: it is public API, frozen
/// since 2.0.0. `kind()` survives, which is what tells the two cases apart.
///
/// Linux keeps its `systemctl` advice. macOS reaches a `podman machine` through
/// a socket, and Windows through a named pipe; each gets the advice for what it
/// reaches.
pub(crate) fn socket_error(path: &str, e: std::io::Error) -> super::PodmanError {
	let endpoint = if cfg!(windows) {
		Endpoint::NamedPipe
	} else if cfg!(target_os = "macos") {
		Endpoint::Socket
	} else {
		return unix_error(path, e);
	};
	let podman_socket = std::env::var("PODMAN_SOCKET").ok();
	let docker_host = std::env::var("DOCKER_HOST").ok();
	let setting = configured_setting(path, podman_socket.as_deref(), docker_host.as_deref());
	machine_error(path, e, setting, endpoint)
}

/// The Linux advice: a socket that is not there, or one that cannot be opened.
fn unix_error(path: &str, e: std::io::Error) -> super::PodmanError {
	let hint = match e.kind() {
		ErrorKind::NotFound => {
			": the Podman API socket is not listening. podman itself is daemonless \
			 and needs no socket, but podup speaks the libpod API and does. Enable it \
			 with `systemctl --user enable --now podman.socket`, or for an account \
			 with no login shell: `sudo -u <user> env XDG_RUNTIME_DIR=/run/user/$(id \
			 -u <user>) systemctl --user enable --now podman.socket`"
		}
		ErrorKind::PermissionDenied => SOCKET_DENIED_HINT,
		_ => "",
	};
	super::PodmanError::Connect(std::io::Error::new(e.kind(), format!("{path}: {e}{hint}")))
}

/// The machine advice, for a named pipe on Windows and a socket on macOS. A
/// setting that chose the path is named first, because it is the first thing
/// to check when nothing answers there. `endpoint` decides what the raw code
/// and a denial mean: `ERROR_PIPE_BUSY` is a pipe's, and a denied named pipe
/// belongs to another user or an elevated process.
fn machine_error(
	path: &str,
	e: std::io::Error,
	setting: Option<(&'static str, String)>,
	endpoint: Endpoint,
) -> super::PodmanError {
	let busy = endpoint == Endpoint::NamedPipe && e.raw_os_error() == Some(ERROR_PIPE_BUSY);
	let hint: std::borrow::Cow<'static, str> = if busy {
		": the machine is not answering; try `podman machine stop` and then `podman machine start`. \
		 If it still fails and the machine runs on WSL: `podman machine stop`, `wsl --shutdown`, \
		 `podman machine start`. `wsl --shutdown` stops every WSL distribution, not only this machine"
			.into()
	} else {
		match e.kind() {
			ErrorKind::NotFound => match setting {
				Some((name, value)) => format!(
					": {name} is set to \"{value}\", which is the first thing to check. \
					 Podman is not running either: start it with `podman machine start`, \
					 or create a machine with `podman machine init` if there is none"
				)
				.into(),
				None => ": Podman is not running. Start it with `podman machine start`, \
					 or create a machine with `podman machine init` if there is none"
					.into(),
			},
			ErrorKind::PermissionDenied => match endpoint {
				Endpoint::NamedPipe => {
					": it belongs to another user or to an elevated process".into()
				}
				Endpoint::Socket => SOCKET_DENIED_HINT.into(),
			},
			_ => "".into(),
		}
	};
	super::PodmanError::Connect(std::io::Error::new(e.kind(), format!("{path}: {e}{hint}")))
}

/// The setting that chose `path`, when one of the environment variables holds
/// it, with its value as written. `npipe://` and `unix://` are stripped before
/// the comparison, as the connection does.
fn configured_setting(
	path: &str,
	podman_socket: Option<&str>,
	docker_host: Option<&str>,
) -> Option<(&'static str, String)> {
	[
		("PODMAN_SOCKET", podman_socket),
		("DOCKER_HOST", docker_host),
	]
	.into_iter()
	.find_map(|(name, value)| {
		let value = value?.trim();
		let bare = value
			.strip_prefix("npipe://")
			.or_else(|| value.strip_prefix("unix://"))
			.unwrap_or(value);
		(!value.is_empty() && bare == path).then(|| (name, value.to_string()))
	})
}

#[cfg(test)]
#[path = "socket_tests.rs"]
mod tests;
