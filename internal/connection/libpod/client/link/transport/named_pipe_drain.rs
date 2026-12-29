//! The flush that waits for the other end of a named pipe to read everything
//! written so far.
//!
//! `FlushFileBuffers` on the client end of a message-mode pipe blocks until
//! the server has read all the data. It cannot run on an async thread, and it
//! cannot run on a blocking task either: the runtime waits for those when
//! `main` returns, so a flush the other end never finishes would keep the
//! process alive. The flush therefore runs on its own named thread, which the
//! process does not wait for, and reports through a oneshot channel.

use std::future::Future;
use std::io;
use std::os::windows::io::{AsHandle, AsRawHandle, OwnedHandle, RawHandle};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use tokio::net::windows::named_pipe::NamedPipeClient;
use tokio::sync::oneshot;
use windows_sys::Win32::Foundation::HANDLE;

use super::ERROR_OPERATION_ABORTED;

/// How long the helper keeps cancelling a flush after its stream was dropped.
const CANCEL_LIMIT: Duration = Duration::from_secs(10);

/// A running flush of a pipe, and the means to cancel it.
#[derive(Debug)]
pub(super) struct Drain {
	/// Taken by `Drop`, which hands it to the thread that keeps cancelling.
	thread: Option<JoinHandle<()>>,
	done: oneshot::Receiver<io::Result<()>>,
	cancelled: Arc<AtomicBool>,
	/// Set by the drain thread when it ends; tests watch it per drain.
	#[cfg(test)]
	ended: Arc<AtomicBool>,
	/// Set when the cancelling helper ends, or when no helper was needed.
	#[cfg(test)]
	helper_ended: Arc<AtomicBool>,
}

impl Drain {
	/// Start the flush on a duplicate of the pipe's handle, so the pipe stays
	/// open until the flush returns even if the client is dropped first.
	pub(super) fn start(pipe: &NamedPipeClient) -> io::Result<Self> {
		let handle = pipe.as_handle().try_clone_to_owned()?;
		let (tx, rx) = oneshot::channel();
		let cancelled = Arc::new(AtomicBool::new(false));
		let flag = Arc::clone(&cancelled);
		#[cfg(test)]
		let ended = Arc::new(AtomicBool::new(false));
		#[cfg(test)]
		let ended_flag = Arc::clone(&ended);
		let thread = std::thread::Builder::new()
			.name("named-pipe-drain".to_owned())
			.spawn(move || {
				let result = if flag.load(Ordering::SeqCst) {
					Err(io::Error::from_raw_os_error(ERROR_OPERATION_ABORTED))
				} else {
					flush(&handle)
				};
				// Closing the duplicate is the last thing the thread does with the pipe.
				drop(handle);
				// The receiver is gone only when the stream was dropped; nobody is waiting.
				let _ = tx.send(result);
				#[cfg(test)]
				ended_flag.store(true, Ordering::SeqCst);
			})?;
		Ok(Self {
			thread: Some(thread),
			done: rx,
			cancelled,
			#[cfg(test)]
			ended,
			#[cfg(test)]
			helper_ended: Arc::new(AtomicBool::new(false)),
		})
	}

	/// Ready once the other end has read everything, or the flush failed.
	pub(super) fn poll(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
		match Pin::new(&mut self.done).poll(cx) {
			Poll::Ready(Ok(result)) => Poll::Ready(result),
			Poll::Ready(Err(_)) => Poll::Ready(Err(io::Error::other(
				"the drain thread ended without a result",
			))),
			Poll::Pending => Poll::Pending,
		}
	}

	/// Whether the drain thread has ended, as seen by the tests.
	#[cfg(test)]
	pub(super) fn ended(&self) -> Arc<AtomicBool> {
		Arc::clone(&self.ended)
	}

	/// Whether the cancelling helper has ended (or was never needed), as seen by the tests.
	#[cfg(test)]
	pub(super) fn helper_ended(&self) -> Arc<AtomicBool> {
		Arc::clone(&self.helper_ended)
	}
}

impl Drop for Drain {
	/// Cancel the flush when the stream is dropped before it finished. This
	/// never joins the thread and never waits for it: the async thread that
	/// drops the stream goes on at once.
	///
	/// The flag covers a drop that comes before the thread reaches the flush.
	/// A drop in the window after the thread's check of the flag and before its
	/// call to `FlushFileBuffers` finds no call to cancel, so the first cancel
	/// does nothing there. Then a helper thread repeats the cancel every 1 ms
	/// until the drain thread has ended, which closes that window. The helper
	/// gives up after `CANCEL_LIMIT` and warns; the pipe then stays open until
	/// podup ends. The helper owns the `JoinHandle`; the duplicate handle stays
	/// open until the drain thread ends, and the process does not wait for
	/// either thread at exit.
	fn drop(&mut self) {
		self.cancelled.store(true, Ordering::SeqCst);
		let Some(thread) = self.thread.take() else {
			#[cfg(test)]
			self.helper_ended.store(true, Ordering::SeqCst);
			return;
		};
		cancel_synchronous_io(thread.as_raw_handle());
		if thread.is_finished() {
			#[cfg(test)]
			self.helper_ended.store(true, Ordering::SeqCst);
			return;
		}
		#[cfg(test)]
		let helper_ended = Arc::clone(&self.helper_ended);
		let spawned = std::thread::Builder::new()
			.name("named-pipe-cancel".to_owned())
			.spawn(move || {
				let started = Instant::now();
				while !thread.is_finished() {
					if started.elapsed() >= CANCEL_LIMIT {
						tracing::warn!(
							"exec: the drain of a pipe did not end within 10 s after its stream was dropped; the pipe stays open until podup ends"
						);
						break;
					}
					std::thread::sleep(Duration::from_millis(1));
					cancel_synchronous_io(thread.as_raw_handle());
				}
				#[cfg(test)]
				helper_ended.store(true, Ordering::SeqCst);
			});
		if let Err(e) = spawned {
			tracing::warn!(
				"exec: cannot start the thread that cancels a drain; the pipe stays open until podup ends: {e}"
			);
			#[cfg(test)]
			self.helper_ended.store(true, Ordering::SeqCst);
		}
	}
}

/// Block until the other end of the pipe has read everything written so far.
#[allow(unsafe_code)]
fn flush(handle: &OwnedHandle) -> io::Result<()> {
	use windows_sys::Win32::Storage::FileSystem::FlushFileBuffers;

	// SAFETY: `handle` is an open handle this thread owns for the duration of the call.
	let ok = unsafe { FlushFileBuffers(handle.as_raw_handle() as HANDLE) };
	if ok == 0 {
		Err(io::Error::last_os_error())
	} else {
		Ok(())
	}
}

/// Make a synchronous call on the thread behind `thread` fail, so a flush that
/// is blocked on it returns.
#[allow(unsafe_code)]
fn cancel_synchronous_io(thread: RawHandle) {
	use windows_sys::Win32::System::IO::CancelSynchronousIo;

	// SAFETY: `thread` is the native handle of the drain thread, kept valid by
	// the `JoinHandle` that is alive while this runs. The handle comes from
	// `CreateThread`, which grants the rights this call needs. A failure (no
	// pending call, or the thread already ended) is ignored on purpose.
	let _ = unsafe { CancelSynchronousIo(thread as HANDLE) };
}
