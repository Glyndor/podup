//! The plain `exec` session: no pseudo-terminal and no stdin, the command's
//! output streamed back as multiplexed frames.

use std::io::Write;

use futures_util::{Stream, StreamExt};

use crate::error::{ComposeError, Result};
use crate::libpod::types::exec::ExecStartConfig;
use crate::libpod::{urlencoded, LogOutput, PodmanError, API_PREFIX};

use crate::backends::engine::observe::query::Engine;

use super::{map_exec_start_err, output, ExecOptions, EXEC_START_TIMEOUT};

impl Engine {
	/// Start the exec and copy its output to stdout and stderr until it ends.
	pub(super) async fn exec_streamed(&self, exec_id: &str, opts: &ExecOptions) -> Result<()> {
		let start_cfg = ExecStartConfig {
			detach: false,
			tty: false,
		};
		let start_path = format!("{API_PREFIX}/exec/{}/start", urlencoded(exec_id));
		let start_resp = self
			.client
			.post_json_stream_within(&start_path, &start_cfg, Some(EXEC_START_TIMEOUT))
			.await
			.map_err(|e| map_exec_start_err(e, opts))?;
		let mut stream = crate::libpod::parse_multiplexed(start_resp.into_body());

		// Lock stdout once for the whole stream instead of re-acquiring the lock
		// (and issuing a syscall) per frame; stdout is ours exclusively on this
		// path. stderr is locked per frame because the tracing subscriber also
		// writes there: holding its lock across the await loop would starve
		// concurrent log emissions. Flush after each frame so exec streams
		// promptly.
		let mut out = std::io::stdout().lock();
		copy_frames(&mut stream, &mut out, &mut PerWriteStderr).await
	}
}

/// Writes to stderr, taking the lock for each write so it is not held across
/// the await: the tracing subscriber writes there too.
struct PerWriteStderr;

impl Write for PerWriteStderr {
	fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
		std::io::stderr().lock().write(buf)
	}

	fn flush(&mut self) -> std::io::Result<()> {
		Ok(())
	}
}

/// What a failed write of an exec frame means for the session, for both the
/// streamed and the piped session. A failure on stdout ends the session with the
/// error. A failure on stderr is logged and the session goes on: the command
/// still runs and its exit status is still reported.
pub(super) fn settle_frame_write(stdout: bool, written: std::io::Result<()>) -> Result<()> {
	match written {
		Ok(()) => Ok(()),
		Err(e) if stdout => Err(ComposeError::Io(e)),
		Err(e) => {
			tracing::debug!("exec: cannot write stderr, the session goes on: {e}");
			Ok(())
		}
	}
}

/// The status of an exec session whose stdout reader closed while the session was
/// still running: 128 + SIGPIPE, as a Unix program ends when its pipe closes. It
/// is reported silently, and the command's own status is not waited for.
pub(super) const READER_CLOSED_STATUS: i64 = 141;

/// Whether a write to the caller's stdout failed because its reader closed, as
/// `head` or `less -q` do after they have what they need. A session that is still
/// running stops with [`READER_CLOSED_STATUS`]; one that has ended reports its own.
pub(super) fn reader_closed(written: &std::io::Result<()>) -> bool {
	matches!(written, Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe)
}

/// The stderr of a copy, through [`settle_frame_write`]: a failed write is never
/// an error of the copy, so only stdout can end it.
struct Lenient<'a, E>(&'a mut E);

impl<E: Write> Write for Lenient<'_, E> {
	fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
		settle_frame_write(false, self.0.write_all(buf)).ok();
		Ok(buf.len())
	}

	fn flush(&mut self) -> std::io::Result<()> {
		settle_frame_write(false, self.0.flush()).ok();
		Ok(())
	}
}

/// Copy the frames of an exec stream to `out` and `err` until the stream ends.
///
/// A failed write to stdout ends the copy: the output the caller asked for
/// cannot be delivered, and the command is not reported as having succeeded. A
/// closed stdout reader ends it at once with [`READER_CLOSED_STATUS`], without
/// reading the rest of the stream. A failed write to stderr does not end the
/// session: the command still runs and its exit status is reported, so the
/// failure is only logged.
async fn copy_frames<S, O, E>(stream: &mut S, out: &mut O, err: &mut E) -> Result<()>
where
	S: Stream<Item = std::result::Result<LogOutput, PodmanError>> + Unpin,
	O: Write,
	E: Write,
{
	let mut err = Lenient(err);
	while let Some(msg) = stream.next().await {
		let frame = msg.map_err(ComposeError::Podman)?;
		match output::write_exec_frame(out, &mut err, frame).and_then(|()| out.flush()) {
			Ok(()) => {}
			Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => {
				return Err(ComposeError::RunExited(READER_CLOSED_STATUS));
			}
			Err(e) => return Err(ComposeError::Io(e)),
		}
	}
	Ok(())
}

#[cfg(test)]
#[path = "streamed_tests.rs"]
mod tests;
