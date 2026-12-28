use super::{judge, listening_seen, Verdict};
use crate::libpod::types::container::ContainerInspect;

fn inspect(json: &str) -> ContainerInspect {
	serde_json::from_str(json).unwrap()
}

#[test]
fn a_running_sidecar_that_was_never_restarted_is_ready() {
	let info = inspect(r#"{"State":{"Status":"running"},"RestartCount":0}"#);
	assert_eq!(judge(&info, 0), Verdict::Ready);
}

#[test]
fn a_sidecar_that_exited_fails_with_its_exit_code() {
	let info = inspect(r#"{"State":{"Status":"exited","ExitCode":3},"RestartCount":0}"#);
	assert_eq!(
		judge(&info, 0),
		Verdict::Failed("it is exited (exit code 3)".to_string())
	);
}

#[test]
fn a_running_sidecar_restarted_since_the_first_look_fails() {
	let info = inspect(r#"{"State":{"Status":"running"},"RestartCount":3}"#);
	assert_eq!(
		judge(&info, 2),
		Verdict::Failed("it was restarted 1 time(s) while it was checked".to_string())
	);
}

#[test]
fn a_running_sidecar_with_restarts_from_before_the_first_look_is_ready() {
	let info = inspect(r#"{"State":{"Status":"running"},"RestartCount":2}"#);
	assert_eq!(judge(&info, 2), Verdict::Ready);
}

#[test]
fn a_dead_sidecar_fails() {
	let info = inspect(r#"{"State":{"Status":"dead","ExitCode":0},"RestartCount":0}"#);
	assert!(matches!(judge(&info, 0), Verdict::Failed(_)));
}

#[test]
fn a_sidecar_that_is_restarting_fails_with_its_exit_code() {
	let info = inspect(r#"{"State":{"Status":"restarting","ExitCode":1},"RestartCount":0}"#);
	assert_eq!(
		judge(&info, 0),
		Verdict::Failed("it is restarting (exit code 1)".to_string())
	);
}

#[test]
fn a_created_sidecar_is_still_pending() {
	let info = inspect(r#"{"State":{"Status":"created"},"RestartCount":0}"#);
	assert_eq!(judge(&info, 0), Verdict::Pending);
}

#[test]
fn a_listening_event_must_be_the_top_level_event_field() {
	assert!(listening_seen(r#"{"event":"listening","port":8080}"#));
	assert!(!listening_seen(r#"{"event":"request","note":"listening"}"#));
	assert!(!listening_seen(r#"{"event":"request","listening":true}"#));
	assert!(!listening_seen("listening on the port"));
}

#[cfg(all(test, unix))]
#[path = "sidecar_settle_tests.rs"]
mod settle;
