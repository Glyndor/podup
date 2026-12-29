//! `podup run -i` without a terminal: the caller's standard input goes to the
//! command, and its output comes back on two channels.
//!
//! This is the one-off counterpart of `podup exec -T -i`. The attach opens
//! before the start, as in `attached.rs`, so the container's first bytes are
//! not lost, and the same pump `exec` uses carries the input and the framed
//! output: the caller's input is forwarded until it ends, then the container
//! sees the end of it; stdout and stderr are separated by the frame headers.
//! The exit code is asked for once the output has ended.

use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};

use tokio::io::AsyncWrite;

use crate::engine::Engine;
use crate::error::{ComposeError, Result};
use crate::libpod::client::Hijacked;

impl Engine {
	/// Send the caller's input to the command, forward its output to the caller,
	/// and return its exit code. The attach and the start are done by the caller.
	pub(super) async fn pump_run(&self, hijacked: Hijacked, container_name: &str) -> Result<i64> {
		self.pump_run_to(
			hijacked,
			container_name,
			tokio::io::stdout(),
			tokio::io::stderr(),
		)
		.await
	}

	/// The run with the output channels given by the caller.
	async fn pump_run_to<O, E>(
		&self,
		hijacked: Hijacked,
		container_name: &str,
		stdout: O,
		stderr: E,
	) -> Result<i64>
	where
		O: AsyncWrite + Unpin,
		E: AsyncWrite + Unpin,
	{
		if let Err(e) = self.pump_run_into(hijacked, stdout, stderr).await {
			// A local write that failed (a full disk, say) lost output whatever the
			// container did. Only `Io` is local: the stream's own errors are `Podman`,
			// and a broken pipe is tolerated by `Tolerant` before it gets here.
			if matches!(e, ComposeError::Io(_)) {
				return Err(e);
			}
			// Still running means the output really was cut short, so the stream
			// failure is the run's error. Stopped means the command finished and
			// only the end of the stream went missing: `wait` reports its code.
			if crate::engine::query::stream_broke_mid_output(
				self.still_running_after_break(container_name).await,
			) {
				return Err(e);
			}
			tracing::debug!("run {container_name}: output ended as the container stopped: {e}");
		}
		self.wait_for_exit(container_name).await
	}

	/// The pump on its own, with the two output channels given by the caller.
	async fn pump_run_into<O, E>(&self, hijacked: Hijacked, stdout: O, stderr: E) -> Result<()>
	where
		O: AsyncWrite + Unpin,
		E: AsyncWrite + Unpin,
	{
		crate::engine::query::pump_piped(
			hijacked.stream,
			self.input.reader(),
			Tolerant::new(stdout),
			Tolerant::new(stderr),
		)
		.await
	}

	/// Without `-i` the caller's standard input is not sent to the command. When
	/// a pipe or a file is there, say so in the debug log. The input is not read.
	pub(super) fn note_ignored_stdin(&self, interactive: bool) {
		if !interactive && !self.input.is_terminal() {
			tracing::debug!("run: the standard input is ignored because -i was not given");
		}
	}
}

/// An output channel of the piped run. Once its reader has closed it, the rest
/// of the output is discarded instead of ending the session: the command is still
/// read to its end, so the exit code it produced is the one reported, as the
/// logs path does.
struct Tolerant<W> {
	inner: W,
	closed: bool,
}

impl<W> Tolerant<W> {
	fn new(inner: W) -> Self {
		Self {
			inner,
			closed: false,
		}
	}
}

/// Turn a broken pipe into `Ok(closed_value)` and remember that it happened.
fn settle<T>(closed: &mut bool, poll: Poll<io::Result<T>>, closed_value: T) -> Poll<io::Result<T>> {
	match poll {
		Poll::Ready(Err(e)) if e.kind() == io::ErrorKind::BrokenPipe => {
			*closed = true;
			Poll::Ready(Ok(closed_value))
		}
		other => other,
	}
}

impl<W: AsyncWrite + Unpin> AsyncWrite for Tolerant<W> {
	fn poll_write(
		self: Pin<&mut Self>,
		cx: &mut Context<'_>,
		buf: &[u8],
	) -> Poll<io::Result<usize>> {
		let this = self.get_mut();
		if this.closed {
			return Poll::Ready(Ok(buf.len()));
		}
		let polled = Pin::new(&mut this.inner).poll_write(cx, buf);
		settle(&mut this.closed, polled, buf.len())
	}

	fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
		let this = self.get_mut();
		if this.closed {
			return Poll::Ready(Ok(()));
		}
		let polled = Pin::new(&mut this.inner).poll_flush(cx);
		settle(&mut this.closed, polled, ())
	}

	fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
		let this = self.get_mut();
		if this.closed {
			return Poll::Ready(Ok(()));
		}
		let polled = Pin::new(&mut this.inner).poll_shutdown(cx);
		settle(&mut this.closed, polled, ())
	}
}

#[cfg(all(test, unix))]
#[path = "piped_tests.rs"]
mod tests;

#[cfg(all(test, unix))]
#[path = "piped_more_tests.rs"]
mod more_tests;
