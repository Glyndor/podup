//! Tests for the machine lookup, on recorded `podman` output: each case is
//! the connection list, the machine list and the machine's inspect as podman
//! printed them. The cases are split by subject into `machine_tests/`.
use super::{lookup, Answer, Lookup};

#[path = "machine_tests/connection.rs"]
mod connection;
#[path = "machine_tests/inspect.rs"]
mod inspect;
#[path = "machine_tests/machine_list.rs"]
mod machine_list;
#[path = "machine_tests/process.rs"]
mod process;

/// What one recorded command answers: the text it printed with exit status 0,
/// or no answer at all.
#[derive(Clone, Copy)]
enum Reply<'a> {
	Printed(&'a str),
	Failed,
}

impl Reply<'_> {
	fn answer(self) -> Answer {
		match self {
			Reply::Printed(text) => Answer::Output(text.to_string()),
			Reply::Failed => Answer::Failed,
		}
	}
}

/// Run the lookup on recorded replies. Returns the outcome and the arguments
/// of each `podman` command it ran.
fn recorded(
	list: Reply<'_>,
	inspect: Reply<'_>,
	machines: Reply<'_>,
) -> (Lookup, Vec<Vec<String>>) {
	let mut calls = Vec::new();
	let outcome = lookup(&mut |args: &[&str]| {
		calls.push(args.iter().map(|a| a.to_string()).collect::<Vec<_>>());
		match args {
			["system", ..] => list.answer(),
			["machine", "list", ..] => machines.answer(),
			_ => inspect.answer(),
		}
	});
	(outcome, calls)
}

/// The inspect of a machine as `podman machine inspect NAME` prints it (no
/// `--format`): a list of `InspectInfo`, whose fields have no JSON tags, so the
/// keys are the Go field names. Hand-written from podman 6.2.1's
/// `pkg/machine/config.go` (`InspectInfo`, `ConnectionConfig`),
/// `pkg/machine/define/vmfile.go` (`VMFile`) and
/// `pkg/machine/vmconfigs/config.go` (`ResourceConfig`, `SSHConfig`). The `Name`
/// is not read by the lookup. A `None` pipe is `null`; a `None` port is an
/// `SSHConfig` without `Port`.
fn inspect_json(pipe: Option<&str>, port: Option<u16>) -> String {
	let pipe = match pipe {
		Some(path) => format!(r#"{{"Path":"{path}"}}"#),
		None => "null".to_string(),
	};
	let port = match port {
		Some(port) => format!(r#","Port":{port}"#),
		None => String::new(),
	};
	format!(
		r#"[{{"ConfigDir":{{"Path":"/home/user/.config/containers/podman/machine/wsl/dev.json"}},"ConnectionInfo":{{"PodmanSocket":{{"Path":"/run/user/1000/podman/podman.sock"}},"PodmanPipe":{pipe}}},"Created":"2026-01-01T10:00:00Z","LastUp":"2026-01-02T10:00:00Z","Name":"dev","Resources":{{"CPUs":4,"DiskSize":100,"Memory":4096,"USBs":[]}},"SSHConfig":{{"IdentityPath":"/home/user/.ssh/podman-machine-default"{port},"RemoteUsername":"user"}},"State":"running","UserModeNetworking":true,"Rootful":false,"Rosetta":false}}]"#
	)
}

const DEFAULT_LIST: &str = r#"[{"Name":"podman-machine-default","URI":"ssh://user@127.0.0.1:50000/run/user/1000/podman/podman.sock","Default":true,"ReadWrite":true},
{"Name":"podman-machine-default-root","URI":"ssh://root@127.0.0.1:50000/run/podman/podman.sock","Default":false,"ReadWrite":true}]"#;
