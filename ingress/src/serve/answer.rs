//! What the filter says when it refuses, and how it lets go of a client.

use std::future::Future;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::time::{timeout, timeout_at, Instant};

use crate::Refusal;

/// How long writing a refusal may take.
const WRITE: Duration = Duration::from_secs(10);

/// How long, and how much, is still read from a client that was answered.
const LINGER: Duration = Duration::from_secs(1);
const LINGER_BYTES: usize = 65_536;

/// The reason phrase of a status the filter sends.
pub(crate) fn reason(status: u16) -> &'static str {
	match status {
		400 => "Bad Request",
		403 => "Forbidden",
		404 => "Not Found",
		408 => "Request Timeout",
		413 => "Content Too Large",
		417 => "Expectation Failed",
		421 => "Misdirected Request",
		429 => "Too Many Requests",
		431 => "Request Header Fields Too Large",
		502 => "Bad Gateway",
		503 => "Service Unavailable",
		504 => "Gateway Timeout",
		505 => "HTTP Version Not Supported",
		_ => "Error",
	}
}

/// `work` within `limit`, when there is one. `None` when it ran out.
pub(crate) async fn within<F: Future>(limit: Option<Duration>, work: F) -> Option<F::Output> {
	match limit {
		Some(limit) => timeout(limit, work).await.ok(),
		None => Some(work.await),
	}
}

/// `work` before `deadline`, when there is one: what is left of the time a whole request has.
pub(crate) async fn before<F: Future>(
	deadline: Option<Instant>,
	work: F,
) -> Result<F::Output, Refusal> {
	match deadline {
		Some(at) => timeout_at(at, work)
			.await
			.map_err(|_| Refusal::new("limit.body-time", 408)),
		None => Ok(work.await),
	}
}

/// Closes the writing side and reads away what the client still sends, so that closing does not reset the
/// connection before the answer arrived (RFC 9112 9.6).
pub(crate) async fn linger<S: AsyncRead + AsyncWrite + Unpin>(client: &mut S) {
	let _ = timeout(LINGER, async {
		let _ = client.shutdown().await;
		let mut chunk = vec![0u8; 4096];
		let mut seen = 0;
		while seen < LINGER_BYTES {
			match client.read(&mut chunk).await {
				Ok(0) | Err(_) => break,
				Ok(read) => seen += read,
			}
		}
	})
	.await;
}

/// Answers `status` with no body and lets the client go.
pub(crate) async fn refuse<S: AsyncRead + AsyncWrite + Unpin>(client: &mut S, status: u16) {
	let text = format!(
		"HTTP/1.1 {status} {}\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
		reason(status)
	);
	let _ = timeout(WRITE, client.write_all(text.as_bytes())).await;
	linger(client).await;
}

#[cfg(test)]
#[path = "answer_tests.rs"]
mod tests;
