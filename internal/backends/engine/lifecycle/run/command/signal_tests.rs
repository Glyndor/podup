use std::time::Duration;

use super::signals::{creation_error, SIGNAL_MAX_FAILURES};
use super::*;
use crate::engine::fake_podman::{self, FakePodman};
use crate::ui::progress::Delegation;

/// A fake that answers the kill route of the container with `status`.
fn fake_kill(status: u16) -> FakePodman {
	fake_podman::start(move |method, target| {
		if method == "POST" && target.contains("/containers/one-off/kill") {
			return (status, String::new());
		}
		(404, r#"{"message":"not found"}"#.to_string())
	})
}

fn engine(fake: &FakePodman) -> Engine {
	Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir())
}

#[tokio::test(start_paused = true)]
async fn a_signal_is_passed_on_to_the_container() {
	for (stop, name) in [(Stop::Interrupt, "SIGINT"), (Stop::Terminate, "SIGTERM")] {
		let fake = fake_kill(204);
		let (mut signals, deliver) = Delegation::local(&[Stop::Interrupt, Stop::Terminate]);
		assert!(deliver(stop));
		engine(&fake)
			.forward_signals("one-off", &mut signals, async {
				tokio::time::sleep(Duration::from_secs(1)).await;
				Ok(())
			})
			.await
			.unwrap();
		let requests = fake.requests.lock().unwrap();
		let kills: Vec<&String> = requests.iter().filter(|r| r.contains("/kill")).collect();
		assert_eq!(kills.len(), 1, "{kills:?}");
		assert!(
			kills[0].contains(&format!("kill?signal={name}")),
			"{kills:?}"
		);
	}
}

#[tokio::test(start_paused = true)]
async fn a_signal_never_delivered_gives_the_run_its_status() {
	let fake = fake_kill(409);
	let (mut signals, deliver) = Delegation::local(&[Stop::Interrupt, Stop::Terminate]);
	assert!(deliver(Stop::Terminate));
	let error = engine(&fake)
		.forward_signals("one-off", &mut signals, async {
			tokio::time::sleep(Duration::from_secs(1)).await;
			Ok(())
		})
		.await
		.unwrap_err();
	assert!(matches!(error, ComposeError::RunExited(143)), "{error:?}");
}

/// A kill the engine fails with an error other than "not running" is passed on
/// again, up to the limit of tries; then the signal is given up and the run keeps
/// the status of its own container.
#[tokio::test(start_paused = true)]
async fn a_signal_the_engine_fails_is_tried_up_to_the_limit_then_given_up() {
	let fake = fake_kill(500);
	let (mut signals, deliver) = Delegation::local(&[Stop::Interrupt, Stop::Terminate]);
	assert!(deliver(Stop::Terminate));
	let outcome = engine(&fake)
		.forward_signals("one-off", &mut signals, async {
			tokio::time::sleep(Duration::from_secs(5)).await;
			Ok(())
		})
		.await;
	assert!(outcome.is_ok(), "{outcome:?}");
	let requests = fake.requests.lock().unwrap();
	let kills = requests.iter().filter(|r| r.contains("/kill")).count();
	assert_eq!(kills, SIGNAL_MAX_FAILURES as usize, "{requests:?}");
}

/// Two signals that arrive while the engine refuses the first: both are passed on,
/// in the order they came, so the container gets SIGINT before SIGTERM.
#[tokio::test(start_paused = true)]
async fn an_undelivered_interrupt_is_passed_on_before_a_later_terminate() {
	use std::sync::atomic::{AtomicBool, Ordering};
	use std::sync::{Arc, Mutex};
	let refused = AtomicBool::new(false);
	let delivered: Arc<Mutex<Vec<&'static str>>> = Arc::new(Mutex::new(Vec::new()));
	let seen = delivered.clone();
	let fake = fake_podman::start(move |method, target| {
		if method == "POST" && target.contains("/kill") {
			if !refused.swap(true, Ordering::SeqCst) {
				return (409, String::new());
			}
			let name = if target.contains("SIGINT") {
				"SIGINT"
			} else {
				"SIGTERM"
			};
			seen.lock().unwrap().push(name);
			return (204, String::new());
		}
		(404, r#"{"message":"not found"}"#.to_string())
	});
	let (mut signals, deliver) = Delegation::local(&[Stop::Interrupt, Stop::Terminate]);
	assert!(deliver(Stop::Interrupt));
	assert!(deliver(Stop::Terminate));
	engine(&fake)
		.forward_signals("one-off", &mut signals, async {
			tokio::time::sleep(Duration::from_secs(5)).await;
			Ok(())
		})
		.await
		.unwrap();
	assert_eq!(*delivered.lock().unwrap(), vec!["SIGINT", "SIGTERM"]);
}

/// A create that fails while a signal is waiting ends the run with the signal's
/// status; the create's error is not what the run returns.
#[test]
fn a_failed_create_under_a_signal_ends_with_the_signal_status() {
	let (mut signals, deliver) = Delegation::local(&[Stop::Interrupt, Stop::Terminate]);
	assert!(deliver(Stop::Terminate));
	let error = creation_error(
		ComposeError::Unsupported("create failed".into()),
		&mut signals,
	);
	assert!(matches!(error, ComposeError::RunExited(143)), "{error:?}");
}

/// A create that fails with no signal waiting keeps its own error.
#[test]
fn a_failed_create_without_a_signal_keeps_its_error() {
	let (mut signals, _deliver) = Delegation::local(&[Stop::Interrupt, Stop::Terminate]);
	let error = creation_error(
		ComposeError::Unsupported("create failed".into()),
		&mut signals,
	);
	assert!(
		matches!(&error, ComposeError::Unsupported(text) if text == "create failed"),
		"{error:?}"
	);
}

/// A signal the engine never delivers replaces only a run's exit status: a
/// session that ends with its own other error keeps that error.
#[tokio::test(start_paused = true)]
async fn an_undelivered_signal_replaces_only_a_run_exit_status() {
	type Session = fn() -> std::result::Result<(), ComposeError>;
	type Expected = fn(&ComposeError) -> bool;
	let cases: [(Session, Expected); 2] = [
		(
			|| Err(ComposeError::Io(std::io::Error::other("boom"))),
			|e: &ComposeError| matches!(e, ComposeError::Io(_)),
		),
		(
			|| Err(ComposeError::RunExited(7)),
			|e: &ComposeError| matches!(e, ComposeError::RunExited(143)),
		),
	];
	for (session, expected) in cases {
		let fake = fake_kill(409);
		let (mut signals, deliver) = Delegation::local(&[Stop::Interrupt, Stop::Terminate]);
		assert!(deliver(Stop::Terminate));
		let error = engine(&fake)
			.forward_signals("one-off", &mut signals, async move {
				tokio::time::sleep(Duration::from_secs(1)).await;
				session()
			})
			.await
			.unwrap_err();
		assert!(expected(&error), "{error:?}");
	}
}

/// A SIGTERM that arrives after the session, while the cleanup runs, is not passed
/// on, and the run does not read it: it stays on the claim, which answers it when
/// the claim is released.
#[tokio::test(start_paused = true)]
async fn a_terminate_during_the_cleanup_is_left_unread_on_the_claim() {
	let fake = fake_kill(204);
	let (mut signals, deliver) = Delegation::local(&[Stop::Interrupt, Stop::Terminate]);
	engine(&fake)
		.forward_signals("one-off", &mut signals, async { Ok(()) })
		.await
		.unwrap();
	assert!(deliver(Stop::Terminate));
	assert_eq!(signals.pending(), Some(Stop::Terminate));
	let requests = fake.requests.lock().unwrap();
	assert!(
		requests.iter().all(|r| !r.contains("/kill")),
		"{requests:?}"
	);
}
