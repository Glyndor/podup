//! A hook whose command never returns must not hold its caller forever, and a
//! hook whose output cannot be written is not failed by it.

use std::io::{self, Write};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::write_hook_frame;
use crate::engine::fake_podman;
use crate::engine::Engine;

#[tokio::test]
async fn a_hook_that_never_finishes_gives_up_on_its_budget() {
	let fake = fake_podman::hook_never_returns(Arc::new(Mutex::new("[]".to_string())));
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let file = crate::parse_str(
		"services:\n  web:\n    image: x\n    pre_stop:\n      - command: sleep 600\n",
	)
	.expect("parse");
	let hook = &file.services["web"].pre_stop[0];

	let result = tokio::time::timeout(
		Duration::from_secs(10),
		engine.run_lifecycle_hook_within("proj-web-1", hook, Some(Duration::from_millis(200))),
	)
	.await
	.expect("the budget must end the wait, not the test");

	assert!(result.is_err(), "an abandoned hook is an error: {result:?}");
}

#[tokio::test]
async fn a_hook_without_a_budget_keeps_the_uncapped_wait() {
	// `None` is the `-1` grace: the wait is not capped by a budget. The hook is
	// the only thing that can end it, so the outer timeout is what ends this test.
	let fake = fake_podman::hook_never_returns(Arc::new(Mutex::new("[]".to_string())));
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let file = crate::parse_str(
		"services:\n  web:\n    image: x\n    pre_stop:\n      - command: sleep 600\n",
	)
	.expect("parse");
	let hook = &file.services["web"].pre_stop[0];

	let waited = tokio::time::timeout(
		Duration::from_millis(300),
		engine.run_lifecycle_hook_within("proj-web-1", hook, None),
	)
	.await;

	assert!(waited.is_err(), "no budget, so the hook is still running");
}

/// A sink whose disk is full: every write fails with `StorageFull`.
struct FullDisk;

impl Write for FullDisk {
	fn write(&mut self, _buf: &[u8]) -> io::Result<usize> {
		Err(io::Error::from(io::ErrorKind::StorageFull))
	}

	fn flush(&mut self) -> io::Result<()> {
		Ok(())
	}
}

/// A hook's output that cannot be written is returned to the caller, which logs
/// it. Whether the hook succeeded is decided by its exit code alone.
#[test]
fn a_hook_frame_that_cannot_be_written_is_returned_for_logging() {
	let err = write_hook_frame(&mut FullDisk, b"hello\n").expect_err("a full disk is reported");
	assert_eq!(err.kind(), io::ErrorKind::StorageFull);
}
