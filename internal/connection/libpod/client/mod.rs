//! HTTP client for the Podman libpod REST API.
//!
//! Reuses HTTP/1.1 connections to the Podman Unix socket (or named pipe on
//! Windows) across requests through the per-socket pool in
//! [`client::pool`](self). Buffered calls acquire a connection, issue one
//! request, and release it on completion; streaming calls take a dedicated
//! connection for the lifetime of the stream and release it when the body
//! drops. See [`Client`] for the full contract.
//!
//! This file owns the [`Client`] struct, the [`MIN_PODMAN_VERSION`] floor
//! (read off the source by `tests/repository/packaging/podman_floor.rs`), the crate-internal
//! [`Result`] alias, and the `mod` declarations that wire the rest of the
//! client together. The supporting code is grouped one concern per folder:
//!
//! - [`verbs`](self::verbs): the HTTP verbs, the `HEAD` path-stat calls and
//!   `ping`.
//! - [`request`](self::request): request building, percent-encoding, and the
//!   transport-level helpers every request shares.
//! - [`send`](self::send): the buffered send path, the streaming send path and
//!   the raw hijack.
//! - [`stream`](self::stream): the streaming response body and the state of
//!   the connection driving it.
//! - [`transport`](self::transport): the platform byte stream and the
//!   socket-error mapping.
//! - [`response`](self::response): status and version decoding, plus the
//!   path-stat header type.
//! - [`pool`](self::pool): the per-socket connection pool.

use std::sync::Arc;

use super::error::PodmanError;

mod dry_run;
mod exchange;
mod init_cleanup;
mod link;
#[cfg(test)]
mod test_peers;
mod verbs;

use exchange::request;
use exchange::response;
use exchange::send;
use link::pool;
use link::stream;
use link::transport;

use pool::ConnPool;
pub(crate) use request::encode::{image_urlencoded, is_valid_object_name, urlencoded};
pub(crate) use response::path_stat::PathStat;
pub(crate) use send::hijack::Hijacked;
// Re-exports for `super::X` from the folders below. Kept here so the
// `super::full`, `super::read_timeout`, `super::meets_minimum`, etc.
// paths continue to resolve at the parent without touching the verb files.
use request::transport::{full, BoxBody};
// The bound every buffered call carries, read from the environment on every
// call. It is crate-visible so a caller that imposes its own deadline can keep
// this one for the calls it does not.
pub(crate) use request::transport::read_timeout;
use response::status::meets_minimum;
pub use stream::stream_body::DrivenBody;

/// Result alias for libpod client calls, fixing the error to [`PodmanError`].
pub type Result<T> = std::result::Result<T, PodmanError>;

/// Podman libpod REST API client.
///
/// Holds an HTTP/1.1 connection pool keyed by socket path. Buffered calls
/// acquire a connection, issue one request, and release the connection on
/// completion; connections that observed an error are dropped instead of
/// returned to the pool. Streaming calls (`get_stream`, `post_json_stream`,
/// `post_empty_stream`, `post_bytes_stream`, `post_stream_body`,
/// `post_json_stream_within`) take a dedicated connection for the lifetime of
/// the stream's response body. The streaming connection lives inside the
/// response body (the inline-driven `DrivenBody`); dropping the
/// body closes the socket, so the [`Client`] does not track streaming
/// connections itself (#1900).
pub struct Client {
	socket_path: String,
	pool: Arc<ConnPool>,
	/// The removals of init containers whose owner was cancelled, still running
	/// in the background; see [`Client::drain_init_cleanups`].
	init_cleanups: Arc<std::sync::Mutex<Vec<tokio::task::JoinHandle<()>>>>,
	/// `--dry-run`: every request that is not a read is refused before it is
	/// sent; see [`Client::with_dry_run`].
	dry_run: bool,
}

/// Lowest Podman release podup accepts, as `(major, minor, patch)`, compared
/// against the `Libpod-API-Version` the server reports. There is no upper
/// bound: a newer release is accepted as it ships.
///
/// `tests/repository/packaging/podman_floor.rs` reads this declaration out of `mod.rs` as text and
/// asserts the value stays in lockstep with `install.sh` and
/// `debian/control`, so the constant stays in this file even though most of
/// the rest of the module split out.
pub(crate) const MIN_PODMAN_VERSION: (u64, u64, u64) = (6, 2, 0);

impl Drop for Client {
	/// Close every held connection. Idle pooled connections are dropped via
	/// the pool's `close`, which wakes any blocked acquirers with a closed
	/// error. Streaming connections live inside their response body
	/// (`DrivenBody`) and close their sockets when
	/// the body is dropped, so the [`Client`] itself does not need to track
	/// them (#1900).
	fn drop(&mut self) {
		self.pool.close();
	}
}

#[cfg(test)]
mod tests;

#[cfg(all(test, unix))]
pub(crate) use test_peers::pre_start_memory;
