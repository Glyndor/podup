//! The machine list, asked when no connection is the default: which machine is
//! used, which is listed, and the cases where the answer is an error.
use super::super::{lookup, pipe_of_machine, Answer, Lookup};
use super::{inspect_json, recorded, Reply, DEFAULT_LIST};

/// With no default connection and one running machine, that machine's pipe is
/// used. The machine list is the second command; no inspect is run.
#[test]
fn no_default_and_one_running_machine_uses_it() {
	let list = r#"[{"Name":"podman-machine-default","Default":false}]"#;
	let machines = r#"[{"Name":"dev","Running":false},{"Name":"work","Running":true}]"#;
	let (outcome, calls) = recorded(
		Reply::Printed(list),
		Reply::Printed("//./pipe/x"),
		Reply::Printed(machines),
	);
	assert_eq!(outcome, Lookup::Pipe("//./pipe/podman-work".to_string()));
	assert_eq!(calls.len(), 2);
	assert_eq!(calls[1], ["machine", "list", "--format", "json"]);
}

/// With no default connection and several running machines, the lookup lists
/// them and chooses none.
#[test]
fn no_default_and_several_running_machines_are_listed() {
	let list = r#"[{"Name":"dev","Default":false}]"#;
	let machines = r#"[{"Name":"dev","Running":true},{"Name":"work","Running":true},{"Name":"old","Running":false}]"#;
	let (outcome, calls) = recorded(
		Reply::Printed(list),
		Reply::Failed,
		Reply::Printed(machines),
	);
	assert_eq!(
		outcome,
		Lookup::Several(vec!["dev".to_string(), "work".to_string()])
	);
	assert_eq!(calls.len(), 2);
}

/// With no default connection and a list that shows no running machine, the
/// absence is verified and the default pipe is tried.
#[test]
fn no_default_and_no_running_machine_is_a_verified_absence() {
	let list = r#"[]"#;
	let machines = r#"[{"Name":"dev","Running":false}]"#;
	let (outcome, calls) = recorded(
		Reply::Printed(list),
		Reply::Failed,
		Reply::Printed(machines),
	);
	assert_eq!(outcome, Lookup::Unknown);
	assert_eq!(calls.len(), 2);
}

/// A machine list that is not JSON cannot be read: an error, not a fallback.
#[test]
fn an_invalid_machine_list_is_an_error() {
	let list = r#"[{"Name":"dev","Default":false}]"#;
	let (outcome, _) = recorded(
		Reply::Printed(list),
		Reply::Failed,
		Reply::Printed("no machines"),
	);
	assert!(matches!(outcome, Lookup::Unverified { .. }), "{outcome:?}");
}

/// A machine list that fails, times out or prints too much is an error, not a
/// fallback, after two commands.
#[test]
fn a_machine_list_that_fails_is_an_error() {
	let list = r#"[{"Name":"dev","Default":false}]"#;
	let (outcome, calls) = recorded(Reply::Printed(list), Reply::Failed, Reply::Failed);
	assert!(matches!(outcome, Lookup::Unverified { .. }), "{outcome:?}");
	assert_eq!(calls.len(), 2);
}

/// A machine list that cannot be run because `podman` is not installed gives the
/// default pipe, after two commands.
#[test]
fn a_machine_list_of_a_missing_podman_uses_the_default_pipe() {
	let mut calls = 0;
	let outcome = lookup(&mut |args: &[&str]| {
		calls += 1;
		match args {
			["system", ..] => Answer::Output(r#"[{"Name":"dev","Default":false}]"#.to_string()),
			_ => Answer::NotInstalled,
		}
	});
	assert_eq!(outcome, Lookup::Unknown);
	assert_eq!(calls, 2);
}

/// The pipe of a machine is `podman-<name>`, unless the name already starts
/// with `podman`.
#[test]
fn the_pipe_of_a_machine_comes_from_its_name() {
	assert_eq!(pipe_of_machine("dev"), "//./pipe/podman-dev");
	assert_eq!(pipe_of_machine("podman-test"), "//./pipe/podman-test");
}

/// Asks the lookup with the recorded answers and checks that podman is asked at
/// most twice.
fn asked_at_most_twice(list: Reply<'_>, inspect: Reply<'_>, machines: Reply<'_>) {
	let (_, calls) = recorded(list, inspect, machines);
	assert!(calls.len() <= 2, "{calls:?}");
}

/// However the answers go, podman is asked at most twice: a default connection
/// whose inspect answers.
#[test]
fn podman_is_asked_at_most_twice_when_the_inspect_answers() {
	let inspect = inspect_json(Some("//./pipe/x"), Some(50000));
	asked_at_most_twice(
		Reply::Printed(DEFAULT_LIST),
		Reply::Printed(&inspect),
		Reply::Failed,
	);
}

/// However the answers go, podman is asked at most twice: a default connection
/// whose inspect does not answer.
#[test]
fn podman_is_asked_at_most_twice_when_the_inspect_fails() {
	asked_at_most_twice(Reply::Printed(DEFAULT_LIST), Reply::Failed, Reply::Failed);
}

/// However the answers go, podman is asked at most twice: no default connection
/// and one running machine.
#[test]
fn podman_is_asked_at_most_twice_with_one_running_machine() {
	asked_at_most_twice(
		Reply::Printed("[]"),
		Reply::Failed,
		Reply::Printed(r#"[{"Name":"a","Running":true}]"#),
	);
}

/// However the answers go, podman is asked at most twice: no default connection
/// and several running machines.
#[test]
fn podman_is_asked_at_most_twice_with_several_running_machines() {
	asked_at_most_twice(
		Reply::Printed("[]"),
		Reply::Failed,
		Reply::Printed(r#"[{"Name":"a","Running":true},{"Name":"b","Running":true}]"#),
	);
}

/// However the answers go, podman is asked at most twice: a connection list that
/// is not JSON.
#[test]
fn podman_is_asked_at_most_twice_when_the_list_is_not_json() {
	asked_at_most_twice(
		Reply::Printed("not json"),
		Reply::Printed("//./pipe/x"),
		Reply::Failed,
	);
}

/// However the answers go, podman is asked at most twice: nothing answers.
#[test]
fn podman_is_asked_at_most_twice_when_nothing_answers() {
	asked_at_most_twice(Reply::Failed, Reply::Failed, Reply::Failed);
}
