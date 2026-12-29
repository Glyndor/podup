//! `run -i` without a terminal, the ends of the run that `piped_tests.rs` does not
//! cover: a stream cut while the state is unknown, the exit code read after the
//! `--rm` order, and a detached run that must not touch the input.
#![cfg(unix)]

use std::io;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};

use tokio::io::AsyncWrite;

use crate::engine::RunOptions;
use crate::error::ComposeError;

use super::tests::{
	attach, compose, cut_frame, engine, fake_full, fake_full_listing, fake_run, frame, options,
	position, Full, Listing, CONTAINER,
};

/// A writer whose reader went away at the flush: the write is taken, the first
/// flush is a broken pipe, and every later call succeeds.
struct FlushBrokenOnce {
	flushed: bool,
}

impl AsyncWrite for FlushBrokenOnce {
	fn poll_write(
		self: Pin<&mut Self>,
		_: &mut Context<'_>,
		buf: &[u8],
	) -> Poll<io::Result<usize>> {
		Poll::Ready(Ok(buf.len()))
	}

	fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
		let this = self.get_mut();
		if this.flushed {
			return Poll::Ready(Ok(()));
		}
		this.flushed = true;
		Poll::Ready(Err(io::ErrorKind::BrokenPipe.into()))
	}

	fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
		Poll::Ready(Ok(()))
	}
}

/// A writer whose first write is a broken pipe; every write after it is recorded.
struct BrokenAtFirstWrite {
	failed_once: bool,
	recorded: Arc<Mutex<Vec<u8>>>,
}

impl AsyncWrite for BrokenAtFirstWrite {
	fn poll_write(
		self: Pin<&mut Self>,
		_: &mut Context<'_>,
		buf: &[u8],
	) -> Poll<io::Result<usize>> {
		let this = self.get_mut();
		if !this.failed_once {
			this.failed_once = true;
			return Poll::Ready(Err(io::ErrorKind::BrokenPipe.into()));
		}
		this.recorded.lock().unwrap().extend_from_slice(buf);
		Poll::Ready(Ok(buf.len()))
	}

	fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
		Poll::Ready(Ok(()))
	}

	fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
		Poll::Ready(Ok(()))
	}
}

#[tokio::test]
async fn a_full_stdout_of_a_stopped_command_is_an_error() {
	let (fake, _) = fake_run(vec![frame(1, b"out\n")], 200, 0);
	let e = engine(&fake, Vec::new(), true);
	let hijacked = attach(&fake).await;

	e.pump_run_to(hijacked, CONTAINER, Full, Vec::new())
		.await
		.expect_err("a stdout write that fails on a full disk loses output, so the run fails");
}

#[tokio::test]
async fn a_cut_stream_of_a_stopped_command_with_a_failed_wait_is_an_error_and_rm_removes_it() {
	let (fake, _) = fake_full(
		vec![frame(1, b"out\n"), cut_frame(1, b"par")],
		(200, 200, 500),
		0,
		"exited",
	);
	let e = engine(&fake, Vec::new(), true);

	e.run(&compose(), "app", options(true))
		.await
		.expect_err("the exit code could not be read, so the run fails");

	let requests = fake.requests.lock().unwrap().clone();
	assert!(
		requests.iter().any(|r| r.starts_with("DELETE")),
		"--rm must remove the container when the wait fails, got {requests:?}"
	);
}

#[tokio::test]
async fn a_reader_that_went_away_at_the_flush_does_not_fail_the_run() {
	let (fake, _) = fake_run(vec![frame(1, b"x\n")], 200, 0);
	let e = engine(&fake, Vec::new(), true);
	let hijacked = attach(&fake).await;

	let code = e
		.pump_run_to(
			hijacked,
			CONTAINER,
			FlushBrokenOnce { flushed: false },
			Vec::new(),
		)
		.await
		.expect("a reader that went away at the flush is not an error of the run");

	assert_eq!(code, 0);
}

#[tokio::test]
async fn a_reader_gone_at_the_first_write_gets_no_more_output_and_the_input_still_arrives() {
	let (fake, received) = fake_full(
		vec![frame(1, b"a\n"), frame(1, b"b\n")],
		(200, 200, 200),
		0,
		"exited",
	);
	let e = engine(&fake, b"abc".to_vec(), true);
	let hijacked = attach(&fake).await;
	let recorded = Arc::new(Mutex::new(Vec::new()));
	let stdout = BrokenAtFirstWrite {
		failed_once: false,
		recorded: recorded.clone(),
	};

	let code = e
		.pump_run_to(hijacked, CONTAINER, stdout, Vec::new())
		.await
		.expect("a reader that went away is not an error of the run");

	assert_eq!(code, 0);
	assert!(
		recorded.lock().unwrap().is_empty(),
		"nothing is written to the reader after its break, got {:?}",
		recorded.lock().unwrap()
	);
	assert_eq!(*received.lock().unwrap(), b"abc".to_vec());
}

#[tokio::test]
async fn a_cut_stream_with_an_unknown_state_is_an_error_and_rm_removes_it() {
	let (fake, _) = fake_full_listing(
		vec![frame(1, b"out\n"), cut_frame(1, b"par")],
		(200, 200, 200),
		0,
		Listing::FailsAfterAttach,
	);
	let e = engine(&fake, Vec::new(), true);

	e.run(&compose(), "app", options(true))
		.await
		.expect_err("the state of the command is unknown, so the run is not reported as exit 0");

	let requests = fake.requests.lock().unwrap().clone();
	assert!(
		requests.iter().any(|r| r.starts_with("DELETE")),
		"--rm must remove the container when its state is unknown, got {requests:?}"
	);
}

#[tokio::test]
async fn the_exit_code_is_read_before_rm_removes_the_container() {
	let (fake, _) = fake_run(vec![], 200, 7);
	let e = engine(&fake, Vec::new(), true);

	let err = e
		.run(&compose(), "app", options(true))
		.await
		.expect_err("a non-zero exit code is reported as the run's status");

	assert!(
		matches!(err, ComposeError::RunExited(7)),
		"expected exit 7, got {err:?}"
	);
	let requests = fake.requests.lock().unwrap().clone();
	assert!(
		position(&requests, "/wait") < position(&requests, "DELETE"),
		"the removal comes after the exit code is read, got {requests:?}"
	);
}

#[tokio::test]
async fn a_detached_run_does_not_attach_nor_send_the_input() {
	let (fake, received) = fake_run(vec![], 200, 0);
	let e = engine(&fake, b"x\n".to_vec(), true);

	e.run(
		&compose(),
		"app",
		RunOptions {
			detach: true,
			..options(true)
		},
	)
	.await
	.unwrap();

	let requests = fake.requests.lock().unwrap().clone();
	assert!(
		!requests.iter().any(|r| r.contains("/attach")),
		"a detached run attaches to nothing, got {requests:?}"
	);
	assert!(
		requests.iter().any(|r| r.contains("/start")),
		"the container is started, got {requests:?}"
	);
	assert!(
		!requests.iter().any(|r| r.starts_with("DELETE")),
		"a detached run deletes nothing, got {requests:?}"
	);
	assert!(
		received.lock().unwrap().is_empty(),
		"no byte of the input is sent to a detached run"
	);
}
