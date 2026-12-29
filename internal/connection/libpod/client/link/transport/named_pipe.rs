//! The write half of a named pipe, and the end of input it can signal.
//!
//! A named pipe has no half-close: `poll_shutdown` on the client does nothing
//! the other end can see, so a command reading its input to the end never
//! finishes. A pipe in message mode, which `podman machine` creates, reads a
//! zero-byte message as the end of input. Such a message is sent once, after
//! the data, when the write half is shut down. Nothing else is ever sent
//! empty, because an empty message would end the input early.
//!
//! The zero-byte message must not overtake data the other end has not read
//! yet: the other end would take the data and the message in one read, and
//! the end of input would be lost. So a shutdown first waits until the other
//! end has read everything written so far (the drain in `named_pipe_drain`),
//! and only then sends the message. That wait is the state machine
//! [`EndPhase`], driven by `poll_shutdown`.

#[cfg(windows)]
use std::io;

/// Windows error codes that mean the other end is gone: a broken pipe, no data
/// to read, a pipe that is not connected, and a flush that a drop cancelled.
const ERROR_BROKEN_PIPE: i32 = 109;
const ERROR_NO_DATA: i32 = 232;
const ERROR_PIPE_NOT_CONNECTED: i32 = 233;
pub(crate) const ERROR_OPERATION_ABORTED: i32 = 995;

/// What shutting down the write half does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shutdown {
	/// Drive the end of input: wait for the other end to read, then send the
	/// zero-byte message that ends the input.
	SendEnd,
	/// The pipe is in byte mode, where a zero-byte write carries no message.
	NotSignalable,
	/// The end of input was already sent, or the session is over.
	AlreadySent,
}

/// Where a shutdown of a message-mode pipe stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EndPhase {
	/// No shutdown has started.
	Idle,
	/// Waiting until the pipe takes writes again. A write the pipe has reported
	/// as done may still be in the kernel; the order of the data is kept by the
	/// pipe and by one write at a time on this stream, so the flush that follows
	/// covers it.
	AwaitingWritable,
	/// Waiting for the other end to read everything written so far. The wait has
	/// no timer on purpose: a command may read its input slowly, or pause for
	/// minutes (a database restore). It is bounded by the session instead. When
	/// the command ends, its output ends, the pump returns and drops this stream
	/// (`piped.rs:143-146`), and the drop cancels the drain. The test
	/// `a_server_that_never_reads_keeps_reads_working_and_the_drop_fast` shows
	/// that reads go on meanwhile and that the drop is fast.
	Draining,
	/// Writing the zero-byte message.
	SendingEnd,
	/// The end of input was sent, or the session ended without it.
	Sent,
}

/// What a finished step of the shutdown reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EndStep {
	/// The pipe takes writes again.
	Writable,
	/// The other end has read everything written so far.
	Drained,
	/// The zero-byte message was written.
	EndWritten,
	/// The other end has gone, so the session is over and nothing more is sent.
	SessionOver,
	/// The drain, the empty write or the wait failed for another reason; the
	/// error is returned and the shutdown ends.
	Failed,
}

/// Decide what shutting down the write half does, from the pipe's mode and
/// where the shutdown stands. A shutdown that is in progress goes on.
pub(crate) const fn shutdown_action(message_mode: bool, phase: EndPhase) -> Shutdown {
	if matches!(phase, EndPhase::Sent) {
		Shutdown::AlreadySent
	} else if message_mode {
		Shutdown::SendEnd
	} else {
		Shutdown::NotSignalable
	}
}

/// The phase that follows `phase` when `step` completes. A step that does not
/// belong to the phase changes nothing, and a session that ends at any point
/// ends the shutdown without the message.
pub(crate) const fn advance(phase: EndPhase, step: EndStep) -> EndPhase {
	match (phase, step) {
		(_, EndStep::SessionOver | EndStep::Failed) => EndPhase::Sent,
		(EndPhase::AwaitingWritable, EndStep::Writable) => EndPhase::Draining,
		(EndPhase::Draining, EndStep::Drained) => EndPhase::SendingEnd,
		(EndPhase::SendingEnd, EndStep::EndWritten) => EndPhase::Sent,
		(other, _) => other,
	}
}

/// The phase a shutdown starts in. When nothing was written since the pipe was
/// opened or since the last drain, the other end has read everything already,
/// so the end is sent at once and no drain is started.
pub(crate) const fn start_phase(written: bool) -> EndPhase {
	if written {
		EndPhase::AwaitingWritable
	} else {
		EndPhase::SendingEnd
	}
}

/// The step that a failed wait or write reports: the session is over for the
/// codes of `session_is_over`, and a failure otherwise.
pub(crate) const fn end_step_for(code: Option<i32>) -> EndStep {
	if session_is_over(code) {
		EndStep::SessionOver
	} else {
		EndStep::Failed
	}
}

/// Whether an error code of the drain or of the empty message means the
/// session is over, rather than a failure to report.
pub(crate) const fn session_is_over(code: Option<i32>) -> bool {
	matches!(
		code,
		Some(
			ERROR_BROKEN_PIPE | ERROR_NO_DATA | ERROR_PIPE_NOT_CONNECTED | ERROR_OPERATION_ABORTED
		)
	)
}

/// Whether a write of `len` bytes may reach the pipe. A zero-length write is a
/// message the other end reads as the end of input, so only data is written.
pub(crate) const fn may_write(len: usize) -> bool {
	len > 0
}

/// The error a write of `len` bytes gets, or `None` when it may go on. Once the
/// drain has started, the other end is about to end its input, so data written
/// after that would be lost while the write reports success.
pub(crate) const fn write_after_end(draining: bool, len: usize) -> Option<std::io::ErrorKind> {
	if draining && len > 0 {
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
	/// Whether data was accepted by the pipe since it was opened or since the
	/// last drain started. A drain covers exactly the data written before it.
	written: bool,
	phase: EndPhase,
	/// The flush that waits for the other end to read. Present only while
	/// `phase` is `Draining`.
	drain: Option<drain::Drain>,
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
			written: false,
			phase: EndPhase::Idle,
			drain: None,
		}
	}

	/// Drive the shutdown one step at a time. Each wait returns `Pending` and
	/// is polled again on the next call, so the caller may poll as often as it
	/// likes; nothing here blocks.
	///
	/// Waiting for the other end is bounded by the other end's own reads, not
	/// by a timer. hyper runs the shutdown of an HTTP connection in the task
	/// spawned at `pool/mod.rs:431` (`tokio::spawn(async move { let _ = conn.await; })`),
	/// which no command awaits, so a drain there ends or is cancelled with that
	/// task. The streaming path is different: `stream_body.rs:97` polls the
	/// connection from `poll_frame`, so a command reading that body waits for
	/// the shutdown too, for as long as the request body is still unread.
	fn poll_end(&mut self, cx: &mut std::task::Context<'_>) -> std::task::Poll<io::Result<()>> {
		use std::task::Poll;

		if self.phase == EndPhase::Idle {
			self.phase = start_phase(self.written);
		}
		loop {
			let outcome = match self.phase {
				EndPhase::Idle | EndPhase::Sent => return Poll::Ready(Ok(())),
				EndPhase::AwaitingWritable => match self.pipe.poll_write_ready(cx) {
					Poll::Ready(ready) => ready
						.and_then(|()| self.start_drain())
						.map(|()| EndStep::Writable),
					Poll::Pending => return Poll::Pending,
				},
				EndPhase::Draining => match self.drain.as_mut() {
					Some(drain) => match drain.poll(cx) {
						Poll::Ready(done) => done.map(|()| EndStep::Drained),
						Poll::Pending => return Poll::Pending,
					},
					None => Err(io::Error::other("the drain of the pipe is missing")),
				},
				EndPhase::SendingEnd => {
					match tokio::io::AsyncWrite::poll_write(
						std::pin::Pin::new(&mut self.pipe),
						cx,
						&[],
					) {
						Poll::Ready(written) => written.map(|_| EndStep::EndWritten),
						Poll::Pending => return Poll::Pending,
					}
				}
			};
			let step = match outcome {
				Ok(step) => step,
				Err(e) => {
					// Whatever the failure, the shutdown ends here and is never
					// pending again; a session that is over is not an error.
					let step = end_step_for(e.raw_os_error());
					self.phase = advance(self.phase, step);
					self.drain = None;
					if step == EndStep::SessionOver {
						tracing::debug!(
							"exec: the other end closed the pipe; the session is over: {e}"
						);
						return Poll::Ready(Ok(()));
					}
					return Poll::Ready(Err(e));
				}
			};
			self.phase = advance(self.phase, step);
			if self.phase != EndPhase::Draining {
				self.drain = None;
			}
		}
	}

	/// Start the flush that waits for the other end to read.
	fn start_drain(&mut self) -> io::Result<()> {
		self.drain = Some(drain::Drain::start(&self.pipe)?);
		self.written = false;
		Ok(())
	}
}

#[cfg(windows)]
impl tokio::io::AsyncRead for PipeStream {
	fn poll_read(
		self: std::pin::Pin<&mut Self>,
		cx: &mut std::task::Context<'_>,
		buf: &mut tokio::io::ReadBuf<'_>,
	) -> std::task::Poll<io::Result<()>> {
		// Reads do not look at the shutdown: the other end's output keeps
		// flowing while the drain waits for its input.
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
		let draining = matches!(
			this.phase,
			EndPhase::Draining | EndPhase::SendingEnd | EndPhase::Sent
		);
		if let Some(kind) = write_after_end(draining, buf.len()) {
			return std::task::Poll::Ready(Err(io::Error::new(
				kind,
				"the end of input was already sent; the data cannot reach the command",
			)));
		}
		if !may_write(buf.len()) {
			return std::task::Poll::Ready(Ok(0));
		}
		let polled = std::pin::Pin::new(&mut this.pipe).poll_write(cx, buf);
		if let std::task::Poll::Ready(Ok(n)) = &polled {
			this.written |= *n > 0;
		}
		polled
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
		match shutdown_action(this.message_mode, this.phase) {
			Shutdown::AlreadySent => Poll::Ready(Ok(())),
			Shutdown::NotSignalable => {
				tracing::debug!(
					"exec: the pipe is in byte mode, so the end of input cannot be signalled"
				);
				Poll::Ready(Ok(()))
			}
			Shutdown::SendEnd => this.poll_end(cx),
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

#[cfg(windows)]
#[path = "named_pipe_drain.rs"]
mod drain;

#[cfg(test)]
#[path = "named_pipe_state_tests.rs"]
mod state_tests;

#[cfg(test)]
#[path = "named_pipe_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "named_pipe_end_tests.rs"]
mod end_tests;
