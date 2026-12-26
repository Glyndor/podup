//! The two waits for a container to end, against a daemon that never answers,
//! answers at once, stalls in the middle of an answer, or closes the connection.
//!
//! The bounded wait gives up when the deadline passes. The uncapped wait keeps
//! waiting, because a container that is still running is what it waits for, and
//! it still ends with an error when the connection is lost.

#![cfg(unix)]

use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixListener;

const WAIT_PATH: &str = "/libpod/containers/web/wait?condition=stopped";

/// What the fake daemon does with a request once it has been read.
#[derive(Clone, Copy)]
enum Daemon {
	/// Keeps the connection open and never writes an answer.
	Silent,
	/// Writes this reply and then closes.
	Answers(&'static [u8]),
	/// Writes this reply, which may end before its declared body, and then keeps
	/// the connection open.
	Stalls(&'static [u8]),
	/// Closes without an answer.
	Closes,
}

/// A fake libpod socket that handles one connection per request.
struct WaitServer {
	sock_path: std::path::PathBuf,
	_dir: tempfile::TempDir,
	task: tokio::task::JoinHandle<()>,
}

impl WaitServer {
	async fn start(daemon: Daemon) -> Self {
		let dir = tempfile::tempdir().unwrap();
		let sock_path = dir.path().join("podman.sock");
		let listener = UnixListener::bind(&sock_path).unwrap();

		let task = tokio::spawn(async move {
			loop {
				let Ok((mut stream, _)) = listener.accept().await else {
					break;
				};
				tokio::spawn(async move {
					let mut buf = Vec::new();
					let mut chunk = [0u8; 1024];
					while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
						match stream.read(&mut chunk).await {
							Ok(0) | Err(_) => return,
							Ok(n) => buf.extend_from_slice(&chunk[..n]),
						}
					}
					match daemon {
						Daemon::Silent => std::future::pending::<()>().await,
						Daemon::Answers(reply) => {
							let _ = stream.write_all(reply).await;
							let _ = stream.flush().await;
						}
						Daemon::Stalls(reply) => {
							let _ = stream.write_all(reply).await;
							let _ = stream.flush().await;
							std::future::pending::<()>().await
						}
						Daemon::Closes => {}
					}
				});
			}
		});

		Self {
			sock_path,
			_dir: dir,
			task,
		}
	}

	fn sock_str(&self) -> String {
		self.sock_path.to_string_lossy().into_owned()
	}
}

impl Drop for WaitServer {
	fn drop(&mut self) {
		self.task.abort();
	}
}

/// A bounded wait gives up when the deadline passes while the daemon never
/// answers. Without the deadline this call would wait for as long as the daemon
/// stays silent.
#[tokio::test]
async fn a_bounded_wait_ends_when_the_daemon_never_answers() {
	let server = WaitServer::start(Daemon::Silent).await;
	let client = crate::libpod::Client::new(server.sock_str());

	let waited = tokio::time::timeout(
		Duration::from_secs(5),
		client.post_empty_json_within::<i64>(WAIT_PATH, Some(Duration::from_millis(100))),
	)
	.await
	.expect("a bounded wait must end well before the test budget");
	let err = waited.expect_err("a silent daemon must not hold a bounded wait");

	assert!(err.is_timeout(), "the wait must end as a timeout: {err}");
}

/// A bounded wait gives up when the daemon sends the head and then stalls in the
/// middle of the declared body, so the deadline covers the body read too.
#[tokio::test]
async fn a_bounded_wait_ends_when_the_body_stalls() {
	let server = WaitServer::start(Daemon::Stalls(
		b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 100\r\n\r\n7",
	))
	.await;
	let client = crate::libpod::Client::new(server.sock_str());

	let waited = tokio::time::timeout(
		Duration::from_secs(5),
		client.post_empty_json_within::<i64>(WAIT_PATH, Some(Duration::from_millis(100))),
	)
	.await
	.expect("a bounded wait must end well before the test budget");
	let err = waited.expect_err("a stalled body must not hold a bounded wait");

	assert!(err.is_timeout(), "the wait must end as a timeout: {err}");
}

/// The uncapped wait is still uncapped: a silent daemon holds it past any short
/// deadline the test can set. This is what `podup wait` and a foreground `run`
/// rely on.
#[tokio::test]
async fn an_uncapped_wait_keeps_waiting_while_the_daemon_is_silent() {
	let server = WaitServer::start(Daemon::Silent).await;
	let client = crate::libpod::Client::new(server.sock_str());

	let waited = tokio::time::timeout(
		Duration::from_millis(300),
		client.post_empty_json_unbounded::<i64>(WAIT_PATH),
	)
	.await;

	assert!(
		waited.is_err(),
		"the uncapped wait must not return on its own"
	);
}

/// The uncapped wait still ends with an error when the connection is lost, so a
/// lost daemon does not hang the command.
#[tokio::test]
async fn an_uncapped_wait_ends_with_an_error_when_the_connection_is_lost() {
	let server = WaitServer::start(Daemon::Closes).await;
	let client = crate::libpod::Client::new(server.sock_str());

	let ended = tokio::time::timeout(
		Duration::from_secs(5),
		client.post_empty_json_unbounded::<i64>(WAIT_PATH),
	)
	.await
	.expect("a lost connection must end the wait well before the test budget");

	assert!(
		ended.is_err(),
		"a lost connection is an error, not an answer"
	);
}

/// A bounded wait returns the status the daemon gives when it answers in time.
/// This is the closest legitimate input: the bound must not change the answer.
#[tokio::test]
async fn a_bounded_wait_returns_the_status_the_daemon_gives() {
	let server = WaitServer::start(Daemon::Answers(
		b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 1\r\n\r\n7",
	))
	.await;
	let client = crate::libpod::Client::new(server.sock_str());

	let code = client
		.post_empty_json_within::<i64>(WAIT_PATH, Some(Duration::from_secs(5)))
		.await
		.expect("an answer within the deadline is returned");

	assert_eq!(code, 7);
}
