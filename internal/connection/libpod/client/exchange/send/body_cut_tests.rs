//! Buffered-path classification of a response whose body is cut after the head.
//!
//! The head arrives, the body stops short, and the socket closes. The failure
//! keeps the hyper error it came with, so the callers that act on a lost answer
//! (the exec-create retry, the lifecycle re-checks) see it the way they see a
//! lost head.

#![cfg(unix)]

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixListener;

use crate::libpod::PodmanError;

/// A fake libpod server. Each connection gets `reply` written after its first
/// request has been read, and is then closed.
struct ReplyServer {
	sock_path: std::path::PathBuf,
	_dir: tempfile::TempDir,
	task: tokio::task::JoinHandle<()>,
}

impl ReplyServer {
	async fn start(reply: &'static [u8]) -> Self {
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
					let _ = stream.write_all(reply).await;
					let _ = stream.flush().await;
					let _ = stream.shutdown().await;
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

impl Drop for ReplyServer {
	fn drop(&mut self) {
		self.task.abort();
	}
}

/// A head that declares 100 bytes of body, of which only a few arrive before the
/// socket closes.
const CUT_BODY: &[u8] =
	b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 100\r\n\r\n{\"ok\":";

/// A body cut after the head is reported as a body failure that keeps its
/// transport cause, so `is_incomplete_message` and `stream_end_kind` classify it.
#[tokio::test]
async fn a_body_cut_after_the_head_keeps_its_transport_classification() {
	let server = ReplyServer::start(CUT_BODY).await;
	let client = crate::libpod::Client::with_pool_size(server.sock_str(), 1);

	let err = client
		.get_json::<serde_json::Value>("/libpod/_ping")
		.await
		.expect_err("a body that stops short must not decode");

	assert!(matches!(err, PodmanError::Body { .. }), "{err:?}");
	assert!(err.is_incomplete_message(), "{err:?}");
	assert!(
		matches!(
			err.stream_end_kind(),
			"body-unexpected-eof" | "incomplete-message"
		),
		"the cut must be named, it was {}",
		err.stream_end_kind()
	);
	assert!(
		err.to_string()
			.starts_with("podman API error (HTTP 0): reading response body"),
		"the message a user reads keeps its wording: {err}"
	);
}

/// A connection that closes before any answer is still a failure of the head,
/// not of the body. This is the closest input that must keep its old path.
#[tokio::test]
async fn a_connection_closed_before_the_head_is_not_a_body_failure() {
	let server = ReplyServer::start(b"").await;
	let client = crate::libpod::Client::with_pool_size(server.sock_str(), 1);

	let err = client
		.get_json::<serde_json::Value>("/libpod/_ping")
		.await
		.expect_err("a connection closed before the head must fail");

	assert!(!matches!(err, PodmanError::Body { .. }), "{err:?}");
}
