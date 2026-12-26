//! Following one container's log across its restarts.
//!
//! A `logs -f` stream ends when its container stops. When the restart policy
//! starts the container again, the follow goes on with it, as `up` attached
//! does (see `attach/follow.rs`). The next stream asks for the lines from the
//! time of the last line printed, and the lines at or before that time are
//! dropped, so nothing is printed twice. A stream that ends while the container
//! still runs, as at `--until`, ends the follow. The follow also ends when the
//! container is removed, or stops and its policy does not start it again.

use std::io::{self, Write};
use std::time::Duration;

use futures_util::StreamExt;

use super::super::options::{LogsDisplay, LogsOptions};
use super::super::Engine;
use super::prefix::LinePrefixer;
use super::stream::{display_label, log_query_with, stop_on_write_error, stream_lost_output};
use super::timestamps::Timeline;
use crate::libpod::{urlencoded, LogOutput, PodmanError, API_PREFIX};

/// The pause before a container that starts again is followed again, and the
/// pause between two readings of a stopped container, so a container that
/// restarts at once does not turn the follow into a tight loop.
const RESTART_PAUSE: Duration = Duration::from_millis(200);

/// How long a stopped container may take to start again before the follow treats
/// it as stopped for good.
const RESTART_WAIT: Duration = Duration::from_secs(5);

/// Where a followed log writes what it prints: `true` for stderr, `false` for
/// stdout. The text it is given is whole lines, each with its prefix.
pub(super) type Sink<'a> = &'a mut (dyn FnMut(bool, &[u8]) -> io::Result<()> + Send);

/// Outcome of following one container's log to its end.
pub(super) enum ConcurrentOutcome {
	/// The stream opened and ran to its end, cleanly.
	Streamed,
	/// The stream never opened. The container may be missing or not yet
	/// created; the parent records it as a tolerated failure.
	OpenFailed(PodmanError),
	/// The stream died while the container was still running, so live output
	/// was truncated (#1104).
	Truncated(PodmanError),
}

/// The standard streams, for a log printed to the terminal. Each write takes
/// the lock for its own length, so no lock is held while a stream is awaited.
fn write_channel(stderr: bool, bytes: &[u8]) -> io::Result<()> {
	if stderr {
		let mut out = io::stderr().lock();
		out.write_all(bytes)?;
		out.flush()
	} else {
		let mut out = io::stdout().lock();
		out.write_all(bytes)?;
		out.flush()
	}
}

/// Prefix the text a channel has ready and hand it to the sink. With `end`, the
/// partial line the prefixer still holds is written too.
fn emit(
	prefixer: &mut LinePrefixer,
	sink: Sink<'_>,
	stderr: bool,
	text: &[u8],
	end: bool,
) -> io::Result<()> {
	let mut buf = Vec::new();
	prefixer.write(&mut buf, text)?;
	if end {
		prefixer.flush_tail(&mut buf);
	}
	if buf.is_empty() {
		return Ok(());
	}
	sink(stderr, &buf)
}

/// The query of a stream that goes on from the last line printed: the lines
/// from its time on, and no tail, since the lines before it were printed.
fn resume_query(opts: &LogsOptions, since: &str) -> String {
	let mut query = format!(
		"stdout=true&stderr=true&follow=true&timestamps=true&since={}",
		urlencoded(since)
	);
	if let Some(until) = &opts.until {
		query.push_str(&format!(
			"&until={}",
			urlencoded(&crate::engine::query::absolute_bound(until))
		));
	}
	query
}

impl Engine {
	/// Follow `container_name`'s log to its end across its restarts, printing it
	/// to the standard streams.
	pub(super) async fn follow_logs(
		&self,
		container_name: &str,
		opts: &LogsOptions,
		display: &LogsDisplay,
	) -> ConcurrentOutcome {
		let mut sink = write_channel;
		self.follow_logs_to(container_name, opts, display, &mut sink)
			.await
	}

	/// [`Engine::follow_logs`] printing to `sink`.
	pub(super) async fn follow_logs_to(
		&self,
		container_name: &str,
		opts: &LogsOptions,
		display: &LogsDisplay,
		sink: Sink<'_>,
	) -> ConcurrentOutcome {
		let prefix = !display.no_log_prefix;
		let allow_color = !display.no_color;
		let label = display_label(container_name, &self.project);
		let mut prefixers = [
			LinePrefixer::new(&label, prefix, allow_color),
			LinePrefixer::new(&label, prefix, allow_color),
		];
		let mut timeline = Timeline::new(opts.timestamps);
		let first_query = log_query_with(opts, true);
		// The restarts the container had when its stream was last read, or `None`
		// when that read failed. A count that has risen since then means the
		// restart policy started it again.
		let mut restarts = self
			.read_restart_state(container_name)
			.await
			.ok()
			.map(|state| state.restarts);
		let mut opened = false;
		loop {
			let query = match &timeline.last {
				Some(last) => resume_query(opts, &last.text),
				None => first_query.clone(),
			};
			timeline.resume_from_last();
			let path = format!(
				"{API_PREFIX}/containers/{}/logs?{query}",
				urlencoded(container_name),
			);
			let resp = match self.client.get_stream(&path).await {
				Ok(resp) => resp,
				Err(e) if !opened => {
					tracing::warn!("logs {container_name}: {e}");
					return ConcurrentOutcome::OpenFailed(e);
				}
				// The container was removed before its restart could be followed.
				Err(e) if e.is_status(404) => {
					tracing::warn!("logs {container_name}: {e}");
					return ConcurrentOutcome::Streamed;
				}
				// The container may still be running, and the lines it writes from
				// here on would not be followed.
				Err(e) => {
					tracing::warn!("logs {container_name}: cannot follow the restart: {e}");
					return ConcurrentOutcome::Truncated(e);
				}
			};
			opened = true;
			let mut stream = crate::libpod::parse_multiplexed(resp.into_body());
			let mut lost: Option<PodmanError> = None;
			let mut sink_failed = false;
			while let Some(msg) = stream.next().await {
				let (channel, bytes) = match msg {
					Ok(LogOutput::StdOut { message }) => (0, message),
					Ok(LogOutput::StdErr { message }) => (1, message),
					// A `logs -f` stream ends when its container stops, and libpod marks
					// that with a chunked terminator. A lost terminator arrives here as
					// an `Err` indistinguishable at the transport layer from a real
					// mid-stream break (#1104), so the container's state is read out of
					// band: if it is still running, live output was truncated and the
					// command fails. A frame that does not parse is a failed read
					// whatever the container was doing.
					//
					// Measured on real 5.4.2 (not repeated on 6.2.0) by restarting the
					// libpod socket under an attached `logs -f`: the container was still
					// running, and the command used to exit 0. docker compose reports
					// `unexpected EOF` and exits 1 on the same failure.
					//
					// The re-check is point-in-time, so a genuine break that coincides
					// with the container stopping is read as a clean end: the transport
					// cannot separate the two, and the container is gone either way.
					Err(e) => {
						let kind = e.stream_end_kind();
						let still_running = self.container_still_running(container_name).await;
						if stream_lost_output(&e, false, still_running) {
							tracing::warn!(
								"logs {container_name}: the stream ended before the output \
								 was complete [{kind}]: {e}"
							);
							lost = Some(e);
						} else {
							tracing::warn!(
								"logs {container_name}: the stream ended as the container \
								 stopped [{kind}]"
							);
						}
						break;
					}
				};
				let text = timeline.feed(channel, &bytes);
				let written = emit(&mut prefixers[channel], sink, channel == 1, &text, false);
				if stop_on_write_error(container_name, written) {
					sink_failed = true;
					break;
				}
			}
			for (channel, prefixer) in prefixers.iter_mut().enumerate() {
				let text = timeline.finish(channel);
				let _ = emit(prefixer, sink, channel == 1, &text, true);
			}
			if let Some(e) = lost {
				return ConcurrentOutcome::Truncated(e);
			}
			if sink_failed {
				return ConcurrentOutcome::Streamed;
			}
			match self
				.restarted_since(container_name, &mut restarts, opts.until.is_none())
				.await
			{
				Ok(true) => {}
				Ok(false) => return ConcurrentOutcome::Streamed,
				// Whether the container runs on is not known, so the follow cannot end
				// as if it had stopped for good.
				Err(e) => {
					tracing::warn!("logs {container_name}: cannot read the container's state: {e}");
					return ConcurrentOutcome::Truncated(e);
				}
			}
			tracing::debug!(
				"logs {container_name}: the container starts again, following it again"
			);
			tokio::time::sleep(RESTART_PAUSE).await;
		}
	}

	/// Whether the container started again since `restarts` was read, and sets
	/// `restarts` to the count it reads now. A count that was never read is set by
	/// the first reading, which is not a restart. A container that still runs with
	/// no new start ended its stream at a bound such as `--until`, so the follow
	/// ends. Without a count to compare with (`resume_unbaselined`, when the
	/// follow has no `--until`), a running container may have started again
	/// unseen, so the follow goes on from the last line printed; the count read
	/// now is the baseline for the next stream. A container that has stopped is
	/// read again for up to `RESTART_WAIT`, while its policy is due to start it.
	async fn restarted_since(
		&self,
		container: &str,
		restarts: &mut Option<i64>,
		resume_unbaselined: bool,
	) -> Result<bool, PodmanError> {
		let deadline = tokio::time::Instant::now() + RESTART_WAIT;
		loop {
			let Some(state) = self.restart_state_if_present(container).await? else {
				return Ok(false);
			};
			let had_baseline = restarts.is_some();
			let risen = restarts.is_some_and(|seen| state.restarts > seen);
			if risen || !had_baseline {
				*restarts = Some(state.restarts);
			}
			if risen {
				return Ok(true);
			}
			if !had_baseline && resume_unbaselined && state.running {
				return Ok(true);
			}
			if state.running || !state.policy_restarts || tokio::time::Instant::now() >= deadline {
				return Ok(false);
			}
			tokio::time::sleep(RESTART_PAUSE).await;
		}
	}
}

#[cfg(all(test, unix))]
#[path = "follow_tests.rs"]
mod tests;

#[cfg(all(test, unix))]
#[path = "follow_resume_tests.rs"]
mod resume_tests;
