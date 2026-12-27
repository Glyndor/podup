//! Machine lookup through the default connection: the machine the connection
//! names is inspected, and its pipe is taken only when the connection matches it.
use super::super::Lookup;
use super::{inspect_json, recorded, Reply, DEFAULT_LIST};

/// The default connection's machine is inspected for its pipe; `podman` is
/// asked for the connection list and then the inspect, two commands.
#[test]
fn the_default_connection_machine_pipe_is_used() {
	let (outcome, calls) = recorded(
		Reply::Printed(DEFAULT_LIST),
		Reply::Printed(&inspect_json(
			Some("//./pipe/podman-machine-default"),
			Some(50000),
		)),
		Reply::Failed,
	);
	assert_eq!(
		outcome,
		Lookup::Pipe("//./pipe/podman-machine-default".to_string())
	);
	assert_eq!(calls.len(), 2);
	assert_eq!(
		calls[1].last().map(String::as_str),
		Some("podman-machine-default")
	);
}

/// The two commands are exactly the connection list, then the inspect of the
/// default connection's machine with no `--format`: with `--format`, podman reads
/// `json` as a Go template and prints the word.
#[test]
fn the_inspect_is_run_without_format() {
	let (_, calls) = recorded(
		Reply::Printed(DEFAULT_LIST),
		Reply::Printed(&inspect_json(
			Some("//./pipe/podman-machine-default"),
			Some(50000),
		)),
		Reply::Failed,
	);
	assert_eq!(
		calls,
		vec![
			vec!["system", "connection", "list", "--format", "json"],
			vec!["machine", "inspect", "podman-machine-default"],
		]
	);
}

/// An inspect that prints the word `json` is not a machine's inspect: the answer
/// is an error, and no pipe is taken.
#[test]
fn an_inspect_that_prints_the_word_json_is_an_error() {
	let list = r#"[{"Name":"dev","URI":"ssh://user@127.0.0.1:50004/run/user/1000/podman/podman.sock","Default":true}]"#;
	let (outcome, calls) = recorded(
		Reply::Printed(list),
		Reply::Printed("json\n"),
		Reply::Failed,
	);
	assert!(matches!(outcome, Lookup::Unverified { .. }), "{outcome:?}");
	assert_eq!(calls.len(), 2);
}

/// A machine with another name is found through its default connection, which
/// is the case a `podman machine init dev` creates.
#[test]
fn a_machine_with_another_name_is_found() {
	let list = r#"[{"Name":"dev","URI":"ssh://user@127.0.0.1:50001/run/user/1000/podman/podman.sock","Default":true}]"#;
	let (outcome, calls) = recorded(
		Reply::Printed(list),
		Reply::Printed(&inspect_json(Some("//./pipe/podman-dev"), Some(50001))),
		Reply::Failed,
	);
	assert_eq!(outcome, Lookup::Pipe("//./pipe/podman-dev".to_string()));
	assert_eq!(calls[1].last().map(String::as_str), Some("dev"));
}

/// A rootless connection named `dev-root` is the machine `dev-root`: the suffix
/// is only taken away from a rootful connection.
#[test]
fn a_rootless_connection_named_dev_root_inspects_dev_root() {
	let list = r#"[{"Name":"dev-root","URI":"ssh://user@127.0.0.1:50002/run/user/1000/podman/podman.sock","Default":true}]"#;
	let (outcome, calls) = recorded(
		Reply::Printed(list),
		Reply::Printed(&inspect_json(Some("//./pipe/podman-dev-root"), Some(50002))),
		Reply::Failed,
	);
	assert_eq!(
		outcome,
		Lookup::Pipe("//./pipe/podman-dev-root".to_string())
	);
	assert_eq!(calls[1].last().map(String::as_str), Some("dev-root"));
}

/// The rootful connection `dev-root-root` (user `root`) is the machine `dev-root`.
#[test]
fn a_rootful_connection_of_dev_root_inspects_dev_root() {
	let list = r#"[{"Name":"dev-root-root","URI":"ssh://root@127.0.0.1:50002/run/podman/podman.sock","Default":true}]"#;
	let (outcome, calls) = recorded(
		Reply::Printed(list),
		Reply::Printed(&inspect_json(Some("//./pipe/podman-dev-root"), Some(50002))),
		Reply::Failed,
	);
	assert_eq!(
		outcome,
		Lookup::Pipe("//./pipe/podman-dev-root".to_string())
	);
	assert_eq!(calls[1].last().map(String::as_str), Some("dev-root"));
}

/// The connection `dev-root` with user `root` is the rootful connection of the
/// machine `dev`, so the machine `dev` is inspected.
#[test]
fn a_rootful_connection_named_dev_root_inspects_dev() {
	let list = r#"[{"Name":"dev-root","URI":"ssh://root@127.0.0.1:50003/run/podman/podman.sock","Default":true}]"#;
	let (outcome, calls) = recorded(
		Reply::Printed(list),
		Reply::Printed(&inspect_json(Some("//./pipe/podman-dev"), Some(50003))),
		Reply::Failed,
	);
	assert_eq!(outcome, Lookup::Pipe("//./pipe/podman-dev".to_string()));
	assert_eq!(calls[1].last().map(String::as_str), Some("dev"));
}

/// The rootful connection of the default machine, `podman-machine-default-root`,
/// inspects `podman-machine-default`.
#[test]
fn a_rootful_default_connection_inspects_its_machine() {
	let list = r#"[{"Name":"podman-machine-default-root","URI":"ssh://root@127.0.0.1:50000/run/podman/podman.sock","Default":true}]"#;
	let (outcome, calls) = recorded(
		Reply::Printed(list),
		Reply::Printed(&inspect_json(
			Some("//./pipe/podman-machine-default"),
			Some(50000),
		)),
		Reply::Failed,
	);
	assert_eq!(
		outcome,
		Lookup::Pipe("//./pipe/podman-machine-default".to_string())
	);
	assert_eq!(
		calls[1].last().map(String::as_str),
		Some("podman-machine-default")
	);
}

/// When the machine's SSH port is not the port of the connection, the machine is
/// not the connection's: no pipe is taken, from it or from any other machine.
#[test]
fn a_port_that_differs_is_an_error_and_never_a_pipe() {
	let list = r#"[{"Name":"dev","URI":"ssh://user@127.0.0.1:50004/run/user/1000/podman/podman.sock","Default":true}]"#;
	let (outcome, calls) = recorded(
		Reply::Printed(list),
		Reply::Printed(&inspect_json(Some("//./pipe/podman-dev"), Some(50009))),
		Reply::Printed(r#"[{"Name":"work","Running":true}]"#),
	);
	assert!(matches!(outcome, Lookup::Unverified { .. }), "{outcome:?}");
	assert_eq!(calls.len(), 2);
}

/// A machine inspect without an SSH port cannot be matched to the connection, so
/// it is an error and no pipe is taken.
#[test]
fn a_machine_without_an_ssh_port_is_an_error() {
	let list = r#"[{"Name":"dev","URI":"ssh://user@127.0.0.1:50004/run/user/1000/podman/podman.sock","Default":true}]"#;
	let (outcome, calls) = recorded(
		Reply::Printed(list),
		Reply::Printed(&inspect_json(Some("//./pipe/podman-dev"), None)),
		Reply::Failed,
	);
	assert!(matches!(outcome, Lookup::Unverified { .. }), "{outcome:?}");
	assert_eq!(calls.len(), 2);
}

/// A default connection with no URI cannot be matched to its machine: an error,
/// after one command.
#[test]
fn a_default_connection_without_a_uri_is_an_error() {
	let list = r#"[{"Name":"dev","Default":true}]"#;
	let (outcome, calls) = recorded(
		Reply::Printed(list),
		Reply::Printed(&inspect_json(Some("//./pipe/podman-dev"), Some(50004))),
		Reply::Failed,
	);
	assert!(matches!(outcome, Lookup::Unverified { .. }), "{outcome:?}");
	assert_eq!(calls.len(), 1);
}

/// A default connection whose URI is not an ssh:// address cannot be matched to
/// its machine: an error, after one command.
#[test]
fn a_default_connection_with_a_malformed_uri_is_an_error() {
	let list = r#"[{"Name":"dev","URI":"unix:///run/podman/podman.sock","Default":true}]"#;
	let (outcome, calls) = recorded(
		Reply::Printed(list),
		Reply::Printed(&inspect_json(Some("//./pipe/podman-dev"), Some(50004))),
		Reply::Failed,
	);
	assert!(matches!(outcome, Lookup::Unverified { .. }), "{outcome:?}");
	assert_eq!(calls.len(), 1);
}

/// A default connection whose machine inspect does not answer cannot be verified:
/// an error, not a fallback to the default pipe.
#[test]
fn a_default_connection_whose_inspect_does_not_answer_is_an_error() {
	let list = r#"[{"Name":"prod","URI":"ssh://deploy@127.0.0.1:50005/run/podman/podman.sock","Default":true}]"#;
	let (outcome, calls) = recorded(Reply::Printed(list), Reply::Failed, Reply::Failed);
	assert!(matches!(outcome, Lookup::Unverified { .. }), "{outcome:?}");
	assert_eq!(calls.len(), 2);
}

/// A default connection whose machine inspect is not JSON cannot be verified.
#[test]
fn an_inspect_that_is_not_json_is_an_error() {
	let list = r#"[{"Name":"dev","URI":"ssh://user@127.0.0.1:50004/run/user/1000/podman/podman.sock","Default":true}]"#;
	let (outcome, _) = recorded(
		Reply::Printed(list),
		Reply::Printed("//./pipe/podman-dev\r\n"),
		Reply::Failed,
	);
	assert!(matches!(outcome, Lookup::Unverified { .. }), "{outcome:?}");
}

/// An inspect that lists no machine cannot be verified.
#[test]
fn an_inspect_with_no_machine_is_an_error() {
	let list = r#"[{"Name":"dev","URI":"ssh://user@127.0.0.1:50004/run/user/1000/podman/podman.sock","Default":true}]"#;
	let (outcome, _) = recorded(Reply::Printed(list), Reply::Printed("[]"), Reply::Failed);
	assert!(matches!(outcome, Lookup::Unverified { .. }), "{outcome:?}");
}

/// A machine that has no pipe in its configuration is not a local one either.
#[test]
fn a_machine_without_a_pipe_is_reported_as_remote() {
	let list = r#"[{"Name":"dev","URI":"ssh://user@127.0.0.1:50004/run/user/1000/podman/podman.sock","Default":true}]"#;
	let (outcome, _) = recorded(
		Reply::Printed(list),
		Reply::Printed(&inspect_json(None, Some(50004))),
		Reply::Failed,
	);
	assert_eq!(outcome, Lookup::Remote("dev".to_string()));
}

/// With two connections, the default one listed second: the inspect asks for the
/// default connection's machine, and its pipe is the one used.
#[test]
fn the_default_connection_listed_second_is_the_one_inspected() {
	let list = r#"[{"Name":"other","URI":"ssh://user@127.0.0.1:50001/run/user/1000/podman/podman.sock","Default":false,"ReadWrite":true},
{"Name":"podman-machine-default","URI":"ssh://user@127.0.0.1:50000/run/user/1000/podman/podman.sock","Default":true,"ReadWrite":true}]"#;
	let (outcome, calls) = recorded(
		Reply::Printed(list),
		Reply::Printed(&inspect_json(
			Some("//./pipe/podman-machine-default"),
			Some(50000),
		)),
		Reply::Failed,
	);
	assert_eq!(
		outcome,
		Lookup::Pipe("//./pipe/podman-machine-default".to_string())
	);
	assert_eq!(calls.len(), 2, "{calls:?}");
	assert_eq!(
		calls[1].last().map(String::as_str),
		Some("podman-machine-default")
	);
}
