//! The write half of a named pipe, and the end of input it can signal.
//!
//! A named pipe has no half-close: `poll_shutdown` on the client does nothing
//! the other end can see, so a command reading its input to the end never
//! finishes. A pipe in message mode, which `podman machine` creates, reads a
//! zero-byte message as the end of input. Such a message is sent once, after
//! the data, when the write half is shut down. Nothing else is ever sent
//! empty, because an empty message would end the input early.

#[cfg(windows)]
use std::io;

/// What shutting down the write half does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shutdown {
	/// Send the zero-byte message that ends the input.
	SendEnd,
	/// The pipe is in byte mode, where a zero-byte write carries no message.
	NotSignalable,
	/// The end of input was already sent.
	AlreadySent,
}

/// Decide what shutting down the write half does, from the pipe's mode and
/// whether the end of input was already sent.
pub(crate) const fn shutdown_action(message_mode: bool, end_sent: bool) -> Shutdown {
	if end_sent {
		Shutdown::AlreadySent
	} else if message_mode {
		Shutdown::SendEnd
	} else {
		Shutdown::NotSignalable
	}
}

/// Whether a write of `len` bytes may reach the pipe. A zero-length write is a
/// message the other end reads as the end of input, so only data is written.
pub(crate) const fn may_write(len: usize) -> bool {
	len > 0
}

/// The error a write of `len` bytes gets, or `None` when it may go on. Once the
/// end of input was sent, the other end has stopped reading, so data written
/// after it would be lost while the write reports success.
pub(crate) const fn write_after_end(end_sent: bool, len: usize) -> Option<std::io::ErrorKind> {
	if end_sent && len > 0 {
		Some(std::io::ErrorKind::BrokenPipe)
	} else {
		None
	}
}

/// A client end of a named pipe. Reads pass through; the write half ends the
/// input once, when it is shut down, if the pipe is in message mode.
#[cfg(windows)]
#[derive(Debug)]
pub(crate) struct PipeStream {
	pipe: tokio::net::windows::named_pipe::NamedPipeClient,
	message_mode: bool,
	end_sent: bool,
}

#[cfg(windows)]
impl PipeStream {
	/// Wrap an open client end. A pipe whose mode cannot be read is taken for
	/// byte mode, so no end of input is sent on it.
	pub(crate) fn new(pipe: tokio::net::windows::named_pipe::NamedPipeClient) -> Self {
		use std::os::windows::io::AsRawHandle;

		let message_mode = is_message_mode(pipe.as_raw_handle()).unwrap_or_else(|e| {
			tracing::debug!("exec: cannot read the pipe mode, so no end of input is sent: {e}");
			false
		});
		Self {
			pipe,
			message_mode,
			end_sent: false,
		}
	}
}

#[cfg(windows)]
impl tokio::io::AsyncRead for PipeStream {
	fn poll_read(
		self: std::pin::Pin<&mut Self>,
		cx: &mut std::task::Context<'_>,
		buf: &mut tokio::io::ReadBuf<'_>,
	) -> std::task::Poll<io::Result<()>> {
		std::pin::Pin::new(&mut self.get_mut().pipe).poll_read(cx, buf)
	}
}

#[cfg(windows)]
impl tokio::io::AsyncWrite for PipeStream {
	fn poll_write(
		self: std::pin::Pin<&mut Self>,
		cx: &mut std::task::Context<'_>,
		buf: &[u8],
	) -> std::task::Poll<io::Result<usize>> {
		let this = self.get_mut();
		if let Some(kind) = write_after_end(this.end_sent, buf.len()) {
			return std::task::Poll::Ready(Err(io::Error::new(
				kind,
				"the end of input was already sent; the data cannot reach the command",
			)));
		}
		if !may_write(buf.len()) {
			return std::task::Poll::Ready(Ok(0));
		}
		std::pin::Pin::new(&mut this.pipe).poll_write(cx, buf)
	}

	fn poll_flush(
		self: std::pin::Pin<&mut Self>,
		cx: &mut std::task::Context<'_>,
	) -> std::task::Poll<io::Result<()>> {
		std::pin::Pin::new(&mut self.get_mut().pipe).poll_flush(cx)
	}

	fn poll_shutdown(
		self: std::pin::Pin<&mut Self>,
		cx: &mut std::task::Context<'_>,
	) -> std::task::Poll<io::Result<()>> {
		use std::task::Poll;

		let this = self.get_mut();
		match shutdown_action(this.message_mode, this.end_sent) {
			Shutdown::AlreadySent => Poll::Ready(Ok(())),
			Shutdown::NotSignalable => {
				tracing::debug!(
					"exec: the pipe is in byte mode, so the end of input cannot be signalled"
				);
				Poll::Ready(Ok(()))
			}
			Shutdown::SendEnd => {
				// The data is already written; the empty message follows it.
				if let Poll::Ready(Err(e)) = std::pin::Pin::new(&mut this.pipe).poll_flush(cx) {
					return Poll::Ready(Err(e));
				}
				match std::pin::Pin::new(&mut this.pipe).poll_write(cx, &[]) {
					Poll::Ready(Ok(_)) => {
						this.end_sent = true;
						Poll::Ready(Ok(()))
					}
					Poll::Ready(Err(e)) => Poll::Ready(Err(e)),
					Poll::Pending => Poll::Pending,
				}
			}
		}
	}
}

/// Whether the pipe behind `handle` is in message mode.
#[cfg(windows)]
#[allow(unsafe_code)]
fn is_message_mode(handle: std::os::windows::io::RawHandle) -> io::Result<bool> {
	use windows_sys::Win32::System::Pipes::{GetNamedPipeInfo, PIPE_TYPE_MESSAGE};

	let mut flags = 0u32;
	let mut out_size = 0u32;
	let mut in_size = 0u32;
	let mut instances = 0u32;
	// SAFETY: `handle` is the open client end of a pipe, borrowed from a live
	// `NamedPipeClient`; each out parameter points at a local that outlives the call.
	let ok = unsafe {
		GetNamedPipeInfo(
			handle,
			&mut flags,
			&mut out_size,
			&mut in_size,
			&mut instances,
		)
	};
	if ok == 0 {
		return Err(io::Error::last_os_error());
	}
	Ok(flags & PIPE_TYPE_MESSAGE != 0)
}

#[cfg(test)]
#[path = "named_pipe_tests.rs"]
mod tests;
