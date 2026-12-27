//! The session that carries the caller's standard input.
//!
//! Two things have to hold for `exec -T db psql < dump.sql` to work: the
//! caller's bytes reach the command, and the command's output comes back
//! demultiplexed and unchanged.

use std::io;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWrite, AsyncWriteExt};

use super::pump_piped;
use crate::error::ComposeError;

/// A stdout that holds what it is given until it is flushed, as a buffered
/// stdout does. What has been flushed is shared with the test.
struct Buffered {
	pending: Vec<u8>,
	flushed: Arc<Mutex<Vec<u8>>>,
}

impl AsyncWrite for Buffered {
	fn poll_write(
		self: Pin<&mut Self>,
		_cx: &mut Context<'_>,
		buf: &[u8],
	) -> Poll<io::Result<usize>> {
		self.get_mut().pending.extend_from_slice(buf);
		Poll::Ready(Ok(buf.len()))
	}

	fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
		let this = self.get_mut();
		let pending = std::mem::take(&mut this.pending);
		this.flushed
			.lock()
			.expect("the lock is not poisoned")
			.extend(pending);
		Poll::Ready(Ok(()))
	}

	fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
		self.poll_flush(cx)
	}
}

/// A stderr whose writes fail, as a closed terminal's do.
struct ClosedTerminal;

impl AsyncWrite for ClosedTerminal {
	fn poll_write(
		self: Pin<&mut Self>,
		_cx: &mut Context<'_>,
		_buf: &[u8],
	) -> Poll<io::Result<usize>> {
		Poll::Ready(Err(io::Error::from(io::ErrorKind::Other)))
	}

	fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
		Poll::Ready(Ok(()))
	}

	fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
		Poll::Ready(Ok(()))
	}
}

/// A stdout whose writes or flushes fail with the given kind, as a reader that
/// has closed the pipe or a full disk does.
struct FailingStdout {
	write: Option<io::ErrorKind>,
	flush: Option<io::ErrorKind>,
}

impl AsyncWrite for FailingStdout {
	fn poll_write(
		self: Pin<&mut Self>,
		_cx: &mut Context<'_>,
		buf: &[u8],
	) -> Poll<io::Result<usize>> {
		match self.write {
			Some(kind) => Poll::Ready(Err(io::Error::from(kind))),
			None => Poll::Ready(Ok(buf.len())),
		}
	}

	fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
		match self.flush {
			Some(kind) => Poll::Ready(Err(io::Error::from(kind))),
			None => Poll::Ready(Ok(())),
		}
	}

	fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
		self.poll_flush(cx)
	}
}

/// One multiplexed stdout frame carrying `payload`.
fn stdout_frame(payload: &[u8]) -> Vec<u8> {
	let mut frame = vec![1u8, 0, 0, 0, 0, 0, 0, payload.len() as u8];
	frame.extend_from_slice(payload);
	frame
}

/// One multiplexed stderr frame carrying `payload`.
fn stderr_frame(payload: &[u8]) -> Vec<u8> {
	let mut frame = vec![2u8, 0, 0, 0, 0, 0, 0, payload.len() as u8];
	frame.extend_from_slice(payload);
	frame
}

/// The caller's input reaches the command, and the command's output comes
/// back on the caller's stdout and stderr.
#[tokio::test]
async fn the_callers_input_reaches_the_session_and_the_output_comes_back() {
	let (mut peer, session) = tokio::io::duplex(1024);
	let stdin = std::io::Cursor::new(b"SELECT 1;\n".to_vec());
	let mut stdout = Vec::new();
	let mut stderr = Vec::new();

	// The far end of the session: the command's output, then it waits for
	// the caller's input and ends the session once it has it.
	let peer_task = tokio::spawn(async move {
		peer.write_all(&stdout_frame(b"hello")).await.unwrap();
		peer.write_all(&stderr_frame(b"oops")).await.unwrap();
		let mut received = Vec::new();
		peer.read_to_end(&mut received).await.unwrap();
		peer.shutdown().await.unwrap();
		received
	});

	pump_piped(session, stdin, &mut stdout, &mut stderr)
		.await
		.expect("the session should end cleanly");

	assert_eq!(stdout, b"hello", "the stdout frame must reach stdout");
	assert_eq!(stderr, b"oops", "the stderr frame must reach stderr");
	assert_eq!(
		peer_task.await.unwrap(),
		b"SELECT 1;\n",
		"the caller's input must reach the session"
	);
}

/// The bytes are the command's bytes: a payload that is not valid UTF-8
/// arrives as it was written, and a character split across two frames comes
/// out whole.
#[tokio::test]
async fn the_output_arrives_byte_for_byte() {
	let (mut peer, session) = tokio::io::duplex(1024);
	let stdin = std::io::Cursor::new(Vec::new());
	let mut stdout = Vec::new();
	let mut stderr = Vec::new();

	let peer_task = tokio::spawn(async move {
		peer.write_all(&stdout_frame(b"ok\xFF")).await.unwrap();
		// The two halves of one character, in two frames.
		peer.write_all(&stdout_frame(&"€".as_bytes()[..1]))
			.await
			.unwrap();
		peer.write_all(&stdout_frame(&"€".as_bytes()[1..]))
			.await
			.unwrap();
		let mut received = Vec::new();
		peer.read_to_end(&mut received).await.unwrap();
		peer.shutdown().await.unwrap();
		received
	});

	pump_piped(session, stdin, &mut stdout, &mut stderr)
		.await
		.expect("the session should end cleanly");
	peer_task.await.unwrap();

	let mut expected = b"ok\xFF".to_vec();
	expected.extend_from_slice("€".as_bytes());
	assert_eq!(stdout, expected);
}

/// Output with no newline reaches stdout as its frame arrives, not when the
/// session ends: a prompt that waits for input must be shown while the session
/// is still open.
#[tokio::test]
async fn a_prompt_without_a_newline_is_flushed_while_the_session_is_open() {
	let (mut peer, session) = tokio::io::duplex(1024);
	let flushed = Arc::new(Mutex::new(Vec::new()));
	let stdout = Buffered {
		pending: Vec::new(),
		flushed: flushed.clone(),
	};
	let pump = tokio::spawn(pump_piped(
		session,
		std::io::Cursor::new(Vec::new()),
		stdout,
		tokio::io::sink(),
	));

	peer.write_all(&stdout_frame(b"Password: "))
		.await
		.expect("the frame is written");
	// The peer keeps the session open, so the prompt has to be out already.
	let shown = tokio::time::timeout(Duration::from_secs(2), async {
		while flushed.lock().expect("the lock is not poisoned").is_empty() {
			tokio::time::sleep(Duration::from_millis(5)).await;
		}
	})
	.await;
	assert!(
		shown.is_ok(),
		"the prompt was held back until the session ended"
	);
	assert_eq!(
		*flushed.lock().expect("the lock is not poisoned"),
		b"Password: "
	);

	drop(peer);
	pump.await
		.expect("the pump task finishes")
		.expect("the session ends cleanly");
}

/// A stderr that cannot be written does not end the piped session: the stdout that
/// follows is still delivered, and the call succeeds with the command's status.
#[tokio::test]
async fn a_failed_stderr_write_does_not_end_the_piped_session() {
	let (mut peer, session) = tokio::io::duplex(1024);
	let stdin = std::io::Cursor::new(Vec::new());
	let mut stdout = Vec::new();

	let peer_task = tokio::spawn(async move {
		peer.write_all(&stderr_frame(b"warn\n")).await.unwrap();
		peer.write_all(&stdout_frame(b"row\n")).await.unwrap();
		let mut received = Vec::new();
		peer.read_to_end(&mut received).await.unwrap();
		peer.shutdown().await.unwrap();
	});

	pump_piped(session, stdin, &mut stdout, ClosedTerminal)
		.await
		.expect("a closed stderr is not a failure of the session");
	peer_task.await.unwrap();
	assert_eq!(stdout, b"row\n");
}

/// A closed stdout reader while the session runs ends the piped session at once
/// with 141, as a Unix program ends when its pipe closes.
#[tokio::test]
async fn a_closed_stdout_reader_ends_the_piped_session_with_141() {
	let (mut peer, session) = tokio::io::duplex(1024);
	peer.write_all(&stdout_frame(b"row 1\n")).await.unwrap();
	peer.write_all(&stdout_frame(b"row 2\n")).await.unwrap();
	let stdout = FailingStdout {
		write: Some(io::ErrorKind::BrokenPipe),
		flush: None,
	};
	// The peer stays open until the pump returns, so the end comes from the
	// closed reader and not from the session.
	let err = pump_piped(
		session,
		std::io::Cursor::new(Vec::new()),
		stdout,
		tokio::io::sink(),
	)
	.await
	.expect_err("a closed stdout reader stops the session");
	assert!(matches!(err, ComposeError::RunExited(141)), "{err:?}");
	drop(peer);
}

/// A closed stdout reader found at the final flush, with no frame left to
/// write, also ends the piped session with success.
#[tokio::test]
async fn a_closed_stdout_reader_found_at_the_final_flush_is_a_success() {
	let (peer, session) = tokio::io::duplex(1024);
	drop(peer);
	let stdout = FailingStdout {
		write: None,
		flush: Some(io::ErrorKind::BrokenPipe),
	};
	pump_piped(
		session,
		std::io::Cursor::new(Vec::new()),
		stdout,
		tokio::io::sink(),
	)
	.await
	.expect("a closed stdout reader at the final flush is not a failure");
}

/// A full disk on stdout stays an error of the piped session: the output the
/// caller asked for cannot be delivered.
#[tokio::test]
async fn a_full_disk_on_stdout_stays_an_error_of_the_piped_session() {
	let (mut peer, session) = tokio::io::duplex(1024);
	peer.write_all(&stdout_frame(b"row 1\n")).await.unwrap();
	let stdout = FailingStdout {
		write: Some(io::ErrorKind::StorageFull),
		flush: None,
	};
	let err = pump_piped(
		session,
		std::io::Cursor::new(Vec::new()),
		stdout,
		tokio::io::sink(),
	)
	.await
	.expect_err("a frame that cannot be written is not a success");
	assert!(
		matches!(&err, ComposeError::Io(e) if e.kind() == io::ErrorKind::StorageFull),
		"expected the write error, got {err:?}"
	);
	drop(peer);
}
