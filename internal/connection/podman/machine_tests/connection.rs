//! The connection list: which connection is remote, which is an error, the
//! loopback hosts that name this machine, and the case where podman does not answer.
use super::super::{lookup, Answer, Lookup};
use super::{inspect_json, recorded, Reply};

/// A connection whose URI names another host is a remote connection, even when
/// the port and the user match a local machine: no machine is inspected.
#[test]
fn a_remote_host_with_the_same_port_is_remote_and_not_inspected() {
	let list = r#"[{"Name":"dev","URI":"ssh://user@10.0.0.7:50004/run/user/1000/podman/podman.sock","Default":true}]"#;
	let (outcome, calls) = recorded(
		Reply::Printed(list),
		Reply::Printed(&inspect_json(Some("//./pipe/podman-dev"), Some(50004))),
		Reply::Failed,
	);
	assert_eq!(outcome, Lookup::Remote("dev".to_string()));
	assert_eq!(calls.len(), 1, "{calls:?}");
}

/// A connection list that is not JSON cannot be read: an error, not a fallback
/// to the default pipe, after one command.
#[test]
fn an_invalid_connection_list_is_an_error() {
	let (outcome, calls) = recorded(
		Reply::Printed("Error: not a list"),
		Reply::Printed("//./pipe/x"),
		Reply::Failed,
	);
	assert!(matches!(outcome, Lookup::Unverified { .. }), "{outcome:?}");
	assert_eq!(calls.len(), 1);
}

/// A connection list that fails, times out or prints too much is an error, not a
/// fallback to the default pipe, after one command.
#[test]
fn a_connection_list_that_fails_is_an_error() {
	let (outcome, calls) = recorded(Reply::Failed, Reply::Printed("//./pipe/x"), Reply::Failed);
	assert!(matches!(outcome, Lookup::Unverified { .. }), "{outcome:?}");
	assert_eq!(calls.len(), 1);
}

/// A connection list that cannot be run because `podman` is not installed gives
/// the default pipe, after one command.
#[test]
fn a_connection_list_of_a_missing_podman_uses_the_default_pipe() {
	let mut calls = 0;
	let outcome = lookup(&mut |_args: &[&str]| {
		calls += 1;
		Answer::NotInstalled
	});
	assert_eq!(outcome, Lookup::Unknown);
	assert_eq!(calls, 1);
}

/// When podman does not answer in time, the lookup is an error, after one command.
#[test]
fn a_podman_that_does_not_answer_is_an_error() {
	let (outcome, calls) = recorded(Reply::Failed, Reply::Failed, Reply::Failed);
	assert!(matches!(outcome, Lookup::Unverified { .. }), "{outcome:?}");
	assert_eq!(calls.len(), 1);
}

/// Loopback hosts name this machine: the connection's machine is inspected and
/// its pipe is taken.
fn loopback_is_this_machine(host: &str) {
	let list = format!(
		r#"[{{"Name":"dev","URI":"ssh://user@{host}:50004/run/user/1000/podman/podman.sock","Default":true}}]"#
	);
	let (outcome, calls) = recorded(
		Reply::Printed(&list),
		Reply::Printed(&inspect_json(Some("//./pipe/podman-dev"), Some(50004))),
		Reply::Failed,
	);
	assert_eq!(
		outcome,
		Lookup::Pipe("//./pipe/podman-dev".to_string()),
		"{host}"
	);
	assert_eq!(calls.len(), 2, "{host}: {calls:?}");
}

/// `localhost` names this machine.
#[test]
fn loopback_localhost_is_this_machine() {
	loopback_is_this_machine("localhost");
}

/// `127.0.0.1` names this machine.
#[test]
fn loopback_ipv4_is_this_machine() {
	loopback_is_this_machine("127.0.0.1");
}

/// `[::1]` names this machine.
#[test]
fn loopback_ipv6_is_this_machine() {
	loopback_is_this_machine("[::1]");
}

/// A machine name that starts with `-` would be read by podman as an option: the
/// lookup is an error, and no machine is inspected.
#[test]
fn a_machine_name_that_starts_with_a_dash_is_not_inspected() {
	let list = r#"[{"Name":"-x","URI":"ssh://user@localhost:50004/run/user/1000/podman/podman.sock","Default":true}]"#;
	let (outcome, calls) = recorded(
		Reply::Printed(list),
		Reply::Printed(&inspect_json(Some("//./pipe/podman--x"), Some(50004))),
		Reply::Failed,
	);
	assert!(matches!(outcome, Lookup::Unverified { .. }), "{outcome:?}");
	assert_eq!(calls.len(), 1, "{calls:?}");
}

/// A host that only starts with `localhost` is a remote host, not this machine:
/// the connection is not inspected.
#[test]
fn a_host_that_only_starts_with_localhost_is_remote() {
	let list = r#"[{"Name":"dev","URI":"ssh://user@localhost.example.com:50004/run/user/1000/podman/podman.sock","Default":true}]"#;
	let (outcome, calls) = recorded(
		Reply::Printed(list),
		Reply::Printed(&inspect_json(Some("//./pipe/podman-dev"), Some(50004))),
		Reply::Failed,
	);
	assert_eq!(outcome, Lookup::Remote("dev".to_string()), "{outcome:?}");
	assert_eq!(calls.len(), 1, "{calls:?}");
}
