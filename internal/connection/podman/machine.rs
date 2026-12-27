//! The named pipe of the machine that `podman` uses, for a connection made
//! without `--socket`, `PODMAN_SOCKET` or `DOCKER_HOST`.
//!
//! `podman` sends its commands to its default connection, and that connection
//! names the machine that has the pipe. With a default connection, the machine
//! is checked against the connection's SSH port and then inspected for its pipe:
//! when the two do not match, no pipe is taken from any other machine. With no
//! default connection, the running machines are listed: one running machine is
//! used, several are an error, and none falls back to the default pipe. A
//! command that fails, times out or prints unreadable output is an error, not a
//! fallback: only a missing `podman` program, or a list that shows no running
//! machine, uses the default pipe. Podman is asked at most twice.

use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde::Deserialize;

#[cfg(windows)]
use crate::error::{ComposeError, Result};

/// How long one `podman` command may run before it is stopped.
#[cfg(windows)]
const COMMAND_LIMIT: Duration = Duration::from_secs(5);

/// The most output a `podman` command may print and still answer. Anything
/// longer is no answer.
const OUTPUT_LIMIT: u64 = 4 * 1024 * 1024;

/// What the lookup found.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Lookup {
	/// The pipe of the machine that podman uses.
	Pipe(String),
	/// podman did not say which machine it uses, so the default pipe is tried.
	Unknown,
	/// The default connection is not a local machine. The name is the connection's.
	Remote(String),
	/// The default connection cannot be matched to its machine, so no pipe is
	/// taken from any machine. The name is the connection's.
	Unverified {
		connection: String,
		reason: &'static str,
	},
	/// No default connection, and several machines are running. The names are theirs.
	Several(Vec<String>),
}

/// What one `podman` command answered.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Answer {
	/// The command exited successfully within its limits and printed this.
	Output(String),
	/// The program could not be started because it is not installed.
	NotInstalled,
	/// The command failed, exited with an error, timed out, printed too much or
	/// printed text that is not UTF-8.
	Failed,
}

/// One entry of `podman system connection list --format json`. Only the
/// fields the lookup reads are named.
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Connection {
	name: String,
	#[serde(rename = "URI", default)]
	uri: Option<String>,
	#[serde(default)]
	default: bool,
}

/// One entry of `podman machine list --format json`. Only the fields the
/// lookup reads are named.
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Machine {
	name: String,
	#[serde(default)]
	running: bool,
}

/// One entry of the list that `podman machine inspect NAME` prints as JSON. It
/// is printed as JSON without `--format`; with `--format` podman reads the value
/// as a Go template, so `json` would print the word itself. Only the fields the
/// lookup reads are named, after the Go field names of `InspectInfo`.
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Inspected {
	connection_info: Option<ConnectionInfo>,
	#[serde(rename = "SSHConfig")]
	ssh_config: Option<SshConfig>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ConnectionInfo {
	podman_pipe: Option<PodmanPipe>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct PodmanPipe {
	path: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct SshConfig {
	port: Option<u16>,
}

/// The default connection: `Ok(None)` when the list names none, and an error
/// when the list is not JSON.
fn default_connection(list: &str) -> serde_json::Result<Option<Connection>> {
	let connections: Vec<Connection> = serde_json::from_str(list)?;
	Ok(connections
		.into_iter()
		.find(|connection| connection.default))
}

/// The names of the running machines, or `None` when the list is not JSON.
fn running_machines(list: &str) -> Option<Vec<String>> {
	let machines: Vec<Machine> = serde_json::from_str(list).ok()?;
	Some(
		machines
			.into_iter()
			.filter(|machine| machine.running)
			.map(|machine| machine.name)
			.collect(),
	)
}

/// The user, the host and the port of an `ssh://user@host:port/path` URI, or
/// `None` when the URI is anything else.
fn endpoint_of(uri: &str) -> Option<(&str, &str, u16)> {
	let authority = uri.strip_prefix("ssh://")?.split('/').next()?;
	let (user, host_port) = authority.split_once('@')?;
	let (host, port) = host_port.rsplit_once(':')?;
	if user.is_empty() || host.is_empty() {
		return None;
	}
	Some((user, host, port.parse().ok()?))
}

/// Whether a URI host is this machine: `localhost`, or a loopback address
/// (`127.0.0.0/8`, `::1`, bracketed or not). Any other host is remote.
fn is_loopback(host: &str) -> bool {
	let bare = host
		.strip_prefix('[')
		.and_then(|rest| rest.strip_suffix(']'))
		.unwrap_or(host);
	bare.eq_ignore_ascii_case("localhost")
		|| bare
			.parse::<std::net::IpAddr>()
			.is_ok_and(|address| address.is_loopback())
}

/// The named pipe of a machine, from its name. Podman names the pipe
/// `\\.\pipe\<name>` when the machine's name starts with `podman`, and
/// `\\.\pipe\podman-<name>` otherwise.
fn pipe_of_machine(name: &str) -> String {
	if name.starts_with("podman") {
		format!("//./pipe/{name}")
	} else {
		format!("//./pipe/podman-{name}")
	}
}

/// The machine a connection belongs to. A rootful connection is named
/// `<name>-root` and its URI has the user `root`: then the machine is `<name>`.
/// Any other connection is named after its machine.
fn machine_of<'a>(connection: &'a str, user: &str) -> &'a str {
	if user != "root" {
		return connection;
	}
	connection
		.strip_suffix("-root")
		.filter(|name| !name.is_empty())
		.unwrap_or(connection)
}

/// Find the pipe of the machine that podman uses. `run` runs `podman` with the
/// arguments and says what it answered. At most two commands are run: the
/// connection list, then either the default connection's machine or the
/// machine list.
pub(crate) fn lookup(run: &mut dyn FnMut(&[&str]) -> Answer) -> Lookup {
	let list = match run(&["system", "connection", "list", "--format", "json"]) {
		Answer::Output(list) => list,
		Answer::NotInstalled => {
			tracing::debug!("podman is not installed; using the default pipe");
			return Lookup::Unknown;
		}
		Answer::Failed => {
			return Lookup::Unverified {
				connection: String::new(),
				reason:
					"podman did not list its connections: it failed, timed out or printed too much",
			};
		}
	};
	let connection = match default_connection(&list) {
		Ok(Some(connection)) => connection,
		Ok(None) => return lookup_without_default(run),
		Err(_) => {
			return Lookup::Unverified {
				connection: String::new(),
				reason: "podman's connection list is not valid JSON",
			};
		}
	};
	let Connection { name, uri, .. } = connection;
	let Some((user, host, port)) = uri.as_deref().and_then(endpoint_of) else {
		return Lookup::Unverified {
			connection: name,
			reason: "its URI is missing or is not an ssh:// address",
		};
	};
	if !is_loopback(host) {
		return Lookup::Remote(name);
	}
	let machine = machine_of(&name, user);
	// Podman would read a name that starts with `-` as an option: it is not run.
	if machine.starts_with('-') {
		return Lookup::Unverified {
			connection: name,
			reason: "its machine name starts with '-'",
		};
	}
	let answer = match run(&["machine", "inspect", machine]) {
		Answer::Output(answer) => answer,
		Answer::NotInstalled | Answer::Failed => {
			return Lookup::Unverified {
				connection: name,
				reason: "podman did not inspect the machine",
			};
		}
	};
	let Some(inspected) = serde_json::from_str::<Vec<Inspected>>(&answer)
		.ok()
		.and_then(|machines| machines.into_iter().next())
	else {
		return Lookup::Unverified {
			connection: name,
			reason: "podman's inspect of the machine gave no machine",
		};
	};
	match inspected.ssh_config.and_then(|ssh| ssh.port) {
		Some(found) if found == port => {}
		Some(_) => {
			return Lookup::Unverified {
				connection: name,
				reason: "the machine's SSH port is not the port of the connection",
			};
		}
		None => {
			return Lookup::Unverified {
				connection: name,
				reason: "podman gave the machine no SSH port",
			};
		}
	}
	let pipe = inspected
		.connection_info
		.and_then(|info| info.podman_pipe)
		.and_then(|pipe| pipe.path)
		.unwrap_or_default();
	let pipe = pipe.trim();
	if pipe.is_empty() {
		return Lookup::Remote(name);
	}
	tracing::debug!(
		"using machine {machine} on pipe {pipe}: it is behind podman's default connection {name}"
	);
	Lookup::Pipe(pipe.to_string())
}

/// The lookup when podman names no default connection: the running machines
/// decide. Exactly one is used; several are reported; none falls back.
fn lookup_without_default(run: &mut dyn FnMut(&[&str]) -> Answer) -> Lookup {
	let list = match run(&["machine", "list", "--format", "json"]) {
		Answer::Output(list) => list,
		Answer::NotInstalled => {
			tracing::debug!("podman is not installed; using the default pipe");
			return Lookup::Unknown;
		}
		Answer::Failed => {
			return Lookup::Unverified {
				connection: String::new(),
				reason:
					"podman did not list its machines: it failed, timed out or printed too much",
			};
		}
	};
	let Some(running) = running_machines(&list) else {
		return Lookup::Unverified {
			connection: String::new(),
			reason: "podman's machine list is not valid JSON",
		};
	};
	match running.len() {
		0 => {
			tracing::debug!(
				"podman has no default connection and no running machine; using the default pipe"
			);
			Lookup::Unknown
		}
		1 => {
			let pipe = pipe_of_machine(&running[0]);
			tracing::debug!(
				"using machine {} on pipe {pipe}: it is the only running machine and podman has no default connection",
				running[0]
			);
			Lookup::Pipe(pipe)
		}
		_ => Lookup::Several(running),
	}
}

/// Run `program` with `args` and return its standard output when it exits
/// successfully and the output ends within `limit`. At the limit the command is
/// killed and nothing is returned: `Answer::Failed`. A program that is not
/// installed is `Answer::NotInstalled`. A descendant that keeps the output open
/// does not hold the call past the limit: the reader thread is not joined, it
/// ends by itself when the output's last writer closes it.
pub(crate) fn run_capped(program: &str, args: &[&str], limit: Duration) -> Answer {
	let deadline = Instant::now() + limit;
	let mut child = match Command::new(program)
		.args(args)
		.stdin(Stdio::null())
		.stdout(Stdio::piped())
		.stderr(Stdio::null())
		.spawn()
	{
		Ok(child) => child,
		Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Answer::NotInstalled,
		Err(_) => return Answer::Failed,
	};
	let Some(stdout) = child.stdout.take() else {
		let _ = child.kill();
		let _ = child.wait();
		return Answer::Failed;
	};
	let (sender, receiver) = mpsc::channel();
	std::thread::spawn(move || {
		// The reader stops at one byte past the limit, so its buffer is bounded
		// even when the descendant writes without end.
		let mut out = Vec::new();
		let answer = stdout
			.take(OUTPUT_LIMIT + 1)
			.read_to_end(&mut out)
			.ok()
			.filter(|_| out.len() as u64 <= OUTPUT_LIMIT)
			.map(|_| out);
		let _ = sender.send(answer);
	});
	let status = loop {
		match child.try_wait() {
			Ok(Some(status)) => break Some(status),
			Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
			_ => {
				let _ = child.kill();
				let _ = child.wait();
				break None;
			}
		}
	};
	let Some(status) = status else {
		return Answer::Failed;
	};
	if !status.success() {
		return Answer::Failed;
	}
	let Ok(Some(out)) = receiver.recv_timeout(deadline.saturating_duration_since(Instant::now()))
	else {
		return Answer::Failed;
	};
	match String::from_utf8(out) {
		Ok(text) => Answer::Output(text),
		Err(_) => Answer::Failed,
	}
}

/// The pipe of the machine that podman uses, as podup opens it on Windows.
/// `Ok(None)` means the default pipe is tried.
#[cfg(windows)]
pub(crate) fn default_pipe() -> Result<Option<String>> {
	// The lookup runs at most once per process: its first answer is kept, so a
	// later connection does not start `podman` again.
	static FOUND: std::sync::OnceLock<Lookup> = std::sync::OnceLock::new();
	let found = FOUND
		.get_or_init(|| lookup(&mut |args: &[&str]| run_capped("podman", args, COMMAND_LIMIT)));
	match found {
		Lookup::Pipe(pipe) => Ok(Some(pipe.clone())),
		Lookup::Unknown => Ok(None),
		Lookup::Remote(connection) => Err(ComposeError::Unsupported(format!(
			"remote Podman over `{connection}` is not supported; podup talks to a local \
			 machine. Point PODMAN_SOCKET/--socket at the machine's npipe:// pipe."
		))),
		Lookup::Unverified { connection, reason } => {
			let subject =
				if connection.is_empty() {
					"podman's answer cannot be read".to_string()
				} else {
					format!("podman's default connection `{connection}` cannot be matched to its machine")
				};
			Err(ComposeError::Unsupported(format!(
				"{subject} ({reason}), so podup will not use another machine's pipe; \
				 DOCKER_HOST or --host chooses the engine explicitly, or set PODMAN_SOCKET \
				 to the pipe of the engine to use."
			)))
		}
		Lookup::Several(names) => Err(ComposeError::Unsupported(format!(
			"several Podman machines are running ({}) and podman names no default connection; \
			 set PODMAN_SOCKET to the pipe of the machine to use.",
			names.join(", ")
		))),
	}
}

#[cfg(test)]
#[path = "machine_tests.rs"]
mod tests;
