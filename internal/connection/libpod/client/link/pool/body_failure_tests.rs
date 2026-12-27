//! Pool regression for a response whose body could not be read to the end.
//!
//! The connection that failed to deliver the body cannot carry another response,
//! so the pool drops it instead of handing it to the next caller.

// The fixture binds a `UnixListener`, which is only available on Unix. The
// pool's own unit tests stay cross-platform; this one is skipped on Windows.
#![cfg(unix)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use hyper::{Method, StatusCode};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixListener;

use crate::connection::libpod::client::{full, BoxBody};

/// The request line a stalled body is answered for.
const STALL_REQUEST: &[u8] = b"GET /libpod/_stall ";

/// A fake libpod server. A request for `/libpod/_stall` gets a head that declares
/// 100 bytes of body, five of which arrive; the socket then stays open and silent.
/// Any other request gets a complete answer and keeps the connection for the next
/// request.
struct StallServer {
	sock_path: std::path::PathBuf,
	accepted: Arc<AtomicUsize>,
	_dir: tempfile::TempDir,
	task: tokio::task::JoinHandle<()>,
}

impl StallServer {
	async fn start() -> Self {
		let dir = tempfile::tempdir().unwrap();
		let sock_path = dir.path().join("podman.sock");
		let listener = UnixListener::bind(&sock_path).unwrap();
		let accepted = Arc::new(AtomicUsize::new(0));
		let accepted_clone = accepted.clone();

		let task = tokio::spawn(async move {
			loop {
				let Ok((mut stream, _)) = listener.accept().await else {
					break;
				};
				accepted_clone.fetch_add(1, Ordering::SeqCst);
				tokio::spawn(async move {
					loop {
						let mut buf = Vec::new();
						let mut chunk = [0u8; 1024];
						while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
							match stream.read(&mut chunk).await {
								Ok(0) | Err(_) => return,
								Ok(n) => buf.extend_from_slice(&chunk[..n]),
							}
						}
						if buf.starts_with(STALL_REQUEST) {
							let head = b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 100\r\n\r\n{\"ok\":";
							let _ = stream.write_all(head).await;
							let _ = stream.flush().await;
							// The body never completes and the socket stays open.
							std::future::pending::<()>().await;
							return;
						}
						let answer = b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 2\r\n\r\n{}";
						if stream.write_all(answer).await.is_err() {
							return;
						}
						if stream.flush().await.is_err() {
							return;
						}
					}
				});
			}
		});

		Self {
			sock_path,
			accepted,
			_dir: dir,
			task,
		}
	}

	fn sock_str(&self) -> String {
		self.sock_path.to_string_lossy().into_owned()
	}

	fn accepted(&self) -> usize {
		self.accepted.load(Ordering::SeqCst)
	}
}

impl Drop for StallServer {
	fn drop(&mut self) {
		self.task.abort();
	}
}

/// A `GET` request for `path` with an empty body.
fn get(path: &str) -> hyper::Request<BoxBody> {
	crate::libpod::Client::build_request(Method::GET, path, full(Bytes::new()), None).unwrap()
}

/// A body that stalls after the head fails its read, and the connection that
/// carried it is not handed to the next request: that request opens a second
/// socket and is answered. Without the poisoning it is written to the stalled
/// connection, which never answers, and the bounded wait below expires.
#[tokio::test]
async fn a_connection_whose_body_read_failed_is_not_reused() {
	let server = StallServer::start().await;
	let client = crate::libpod::Client::with_pool_size(server.sock_str(), 1);

	let stalled = client
		.send(get("/libpod/_stall"), Some(Duration::from_secs(5)))
		.await
		.unwrap();
	let err = stalled
		.read_body(Some(Duration::from_millis(200)))
		.await
		.expect_err("a body that never completes must fail its read");
	assert!(err.is_timeout(), "the read must time out: {err}");

	let next = client
		.send(get("/libpod/_ping"), Some(Duration::from_secs(2)))
		.await
		.expect("the next request is written to a connection that can answer");
	let (status, body) = next
		.read_body(Some(Duration::from_secs(2)))
		.await
		.expect("the next request is answered");
	assert_eq!(status, StatusCode::OK);
	assert_eq!(body, b"{}");
	assert_eq!(
		server.accepted(),
		2,
		"the broken connection was dropped and a second one carried the next request"
	);
}

/// A body read to the end releases its connection for reuse, as before. This is
/// the closest legitimate input: a healthy response must not be discarded.
#[tokio::test]
async fn a_body_read_to_the_end_keeps_its_connection() {
	let server = StallServer::start().await;
	let client = crate::libpod::Client::with_pool_size(server.sock_str(), 1);

	for _ in 0..2 {
		let resp = client
			.send(get("/libpod/_ping"), Some(Duration::from_secs(5)))
			.await
			.unwrap();
		let (status, _) = resp
			.read_body(Some(Duration::from_secs(5)))
			.await
			.expect("a complete body reads cleanly");
		assert_eq!(status, StatusCode::OK);
	}
	assert_eq!(
		server.accepted(),
		1,
		"two complete responses ride one connection; got {}",
		server.accepted()
	);
}
