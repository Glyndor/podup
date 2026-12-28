//! An interrupt while attached ends the attach as interrupted. The attach makes
//! no stop request of its own: the caller orders the project's stop.

use crate::compose::types::ComposeFile;
use crate::engine::fake_podman::{self, FakeReply};
use crate::engine::{AttachOptions, AttachOutcome, Engine};
use crate::error::ComposeError;
use crate::ui::progress::{Delegation, Stop};

fn file() -> ComposeFile {
	crate::parse_str("services:\n  web:\n    image: img\n").unwrap()
}

/// An interrupt that is handed to the attach while its container is followed ends
/// the attach as interrupted, with no exit code, and sends no stop or kill.
#[tokio::test]
async fn an_interrupt_while_attached_ends_the_attach_as_interrupted() {
	let fake = fake_podman::start_replying(|_, _| {
		FakeReply::Body(404, r#"{"message":"not found"}"#.to_string())
	});
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let (mut signals, deliver) = Delegation::local(&[Stop::Interrupt, Stop::Terminate]);
	assert!(
		deliver(Stop::Interrupt),
		"the claim did not take the interrupt"
	);

	let summary = engine
		.attach_logs_on(&file(), &AttachOptions::new(), &mut signals)
		.await
		.unwrap();

	assert!(matches!(summary.outcome, AttachOutcome::Interrupted));
	assert_eq!(summary.exit_code, None);
	let requests = fake.requests.lock().unwrap();
	assert!(
		requests
			.iter()
			.all(|r| !r.contains("/stop") && !r.contains("/kill")),
		"the attach stopped a container itself: {requests:?}"
	);
}

/// An `--exit-code-from` naming a service the file does not have is refused
/// before any container request is made.
#[tokio::test]
async fn an_exit_code_service_that_is_not_in_the_file_is_refused_before_any_request() {
	let fake = fake_podman::start_replying(|_, _| {
		FakeReply::Body(404, r#"{"message":"not found"}"#.to_string())
	});
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let options = AttachOptions::new().with_exit_code_from(Some("db".to_string()));

	match engine.attach_logs_with(&file(), &options).await {
		Err(ComposeError::ServiceNotFound(name)) => assert_eq!(name, "db"),
		other => panic!("unexpected {:?}", other.map(|s| s.outcome)),
	}
	assert!(
		fake.requests.lock().unwrap().is_empty(),
		"a request was made: {:?}",
		fake.requests.lock().unwrap()
	);
}
