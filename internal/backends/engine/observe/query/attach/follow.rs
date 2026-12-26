use std::time::Duration;

use futures_util::StreamExt;

use super::phase::StreamEnd;
use super::printer::ChunkPrinter;
use super::Engine;
use crate::libpod::types::container::ContainerInspect;
use crate::libpod::{urlencoded, LogOutput, PodmanError, API_PREFIX};

/// How long a container whose stream has ended may take to run again before the
/// follow treats it as stopped for good.
const RESTART_WAIT: Duration = Duration::from_secs(5);

/// How often the container is read while the follow waits for it to run again,
/// and the pause before a follow starts again, so a container that restarts at
/// once does not turn the follow into a tight loop.
const RESTART_POLL: Duration = Duration::from_millis(200);

/// What the inspect of a container says about a start after its stream ended.
pub(in crate::backends::engine) struct RestartState {
	/// The container reads as running.
	pub(in crate::backends::engine) running: bool,
	/// How many times the restart policy has started the container again.
	pub(in crate::backends::engine) restarts: i64,
	/// Whether the restart policy asks for a start after a stop.
	pub(in crate::backends::engine) policy_restarts: bool,
}

/// What the state of a container whose stream has ended says about its next start.
enum AfterEnd {
	/// The restart count rose: the container started again.
	Restarted,
	/// The container is gone, or stopped and its policy does not start it again.
	Stopped,
	/// The container is up, and its restart count did not rise: its output ended
	/// under a container that is still running.
	StillRunning,
}

/// One line of attached output as it is printed: `{prefix} | {text}`, or the
/// text alone when the prefix is off.
pub(super) fn render_line(prefix: &str, no_log_prefix: bool, text: &str) -> String {
	if no_log_prefix {
		text.to_string()
	} else {
		format!("{prefix} | {text}")
	}
}

/// How one container's log stream is followed.
pub(super) struct Follow<'a> {
	pub(super) service: &'a str,
	pub(super) display: &'a str,
	pub(super) container: &'a str,
	pub(super) timestamps: bool,
	pub(super) no_log_prefix: bool,
	/// Look up the exit status once the container stops, so a clean exit is
	/// told apart from a failure (`--abort-on-container-failure`).
	pub(super) check_failure: bool,
	/// Follow the container again when its restart policy starts it again after
	/// a stop. Off under an abort flag, where the first stop is the event.
	pub(super) follow_restarts: bool,
}

impl Engine {
	/// Follow one container's logs until its stream ends, printing each line.
	/// Returns the service, the container and how the stream ended.
	pub(super) async fn follow_container(&self, follow: Follow<'_>) -> (String, String, StreamEnd) {
		let Follow {
			service,
			display,
			container,
			timestamps,
			no_log_prefix,
			check_failure,
			follow_restarts,
		} = follow;
		// A stream that ends while its container is set to start again is followed
		// again from the moment it ended, so a restart does not end the attach. Only
		// a container that stays down ends the follow.
		let mut since: Option<String> = None;
		// The restarts the container had before the first stream, or `None` when
		// that read failed or the restart policy is not followed.
		let mut restarts = if follow_restarts {
			self.read_restart_state(container)
				.await
				.ok()
				.map(|state| state.restarts)
		} else {
			None
		};
		let end = loop {
			let end = self
				.follow_stream(
					display,
					container,
					timestamps,
					no_log_prefix,
					since.as_deref(),
				)
				.await;
			let ended = now_stamp();
			if end != StreamEnd::ContainerStopped || !follow_restarts {
				break end;
			}
			match self.restarts_after_end(container, &mut restarts).await {
				Ok(AfterEnd::Restarted) => {}
				Ok(AfterEnd::Stopped) => break end,
				// The container is up and did not start again, so the output was cut
				// short: the follow is broken, not stopped, and the others go on.
				Ok(AfterEnd::StillRunning) => {
					let message = format!(
						"attach {display}: the output ended while the container still runs, \
						 and it did not start again"
					);
					tracing::warn!("{message}");
					break StreamEnd::Broke;
				}
				// The container may still be running, so the attach cannot end as stopped.
				Err(e) => {
					let message =
						format!("attach {display}: cannot read the container's state: {e}");
					tracing::warn!("{message}");
					break StreamEnd::Broke;
				}
			}
			let message =
				format!("attach {display}: the container starts again, following it again");
			tracing::debug!("{message}");
			since = Some(ended);
			tokio::time::sleep(RESTART_POLL).await;
		};
		let end = match end {
			StreamEnd::ContainerStopped if check_failure => {
				// A status that cannot be read is reported as a failure: the
				// abort path asks again and surfaces the error, instead of a
				// broken container being taken for a clean one.
				match self.container_exit_code(service, container).await {
					Ok(0) => StreamEnd::ContainerStopped,
					_ => StreamEnd::Failed,
				}
			}
			other => other,
		};
		(service.to_string(), container.to_string(), end)
	}

	/// Read what the inspect of `container` says about a start after a stop.
	pub(in crate::backends::engine) async fn read_restart_state(
		&self,
		container: &str,
	) -> Result<RestartState, PodmanError> {
		let path = format!("{API_PREFIX}/containers/{}/json", urlencoded(container));
		let info = self.client.get_json::<ContainerInspect>(&path).await?;
		Ok(RestartState {
			running: info
				.state
				.as_ref()
				.and_then(|state| state.status.as_deref())
				== Some("running"),
			restarts: info.restart_count.unwrap_or(0),
			policy_restarts: restart_requested(&info),
		})
	}

	/// [`Engine::read_restart_state`], or `None` when the container is gone.
	pub(in crate::backends::engine) async fn restart_state_if_present(
		&self,
		container: &str,
	) -> Result<Option<RestartState>, PodmanError> {
		match self.read_restart_state(container).await {
			Ok(state) => Ok(Some(state)),
			Err(e) if e.is_status(404) => Ok(None),
			Err(e) => Err(e),
		}
	}

	/// What the container whose stream has just ended does next: it restarts when
	/// its policy asks for a restart and its restart count rises within
	/// `RESTART_WAIT`. A count that does not rise means no restart, even when the
	/// container is up, which is `StillRunning`. With no count read before the
	/// stream, an up container is taken to have restarted, and the next end
	/// under the count read now is `StillRunning`. A container that is gone is not
	/// coming back; one whose state cannot be read may still be running, so the
	/// error is returned.
	async fn restarts_after_end(
		&self,
		container: &str,
		restarts: &mut Option<i64>,
	) -> Result<AfterEnd, PodmanError> {
		let Some(first) = self.restart_state_if_present(container).await? else {
			return Ok(AfterEnd::Stopped);
		};
		if !first.policy_restarts {
			return Ok(AfterEnd::Stopped);
		}
		let deadline = tokio::time::Instant::now() + RESTART_WAIT;
		loop {
			let Some(state) = self.restart_state_if_present(container).await? else {
				return Ok(AfterEnd::Stopped);
			};
			// A restart raises the count the policy keeps. Without a rise, a
			// container that is up ended its output under a live container.
			let had_baseline = restarts.is_some();
			let risen = restarts.is_some_and(|seen| state.restarts > seen);
			if risen || !had_baseline {
				*restarts = Some(state.restarts);
			}
			if risen {
				return Ok(AfterEnd::Restarted);
			}
			if state.running {
				// Without a count read before the stream, a running container may have
				// started again unseen: its output is followed from the moment the
				// stream ended. The count read now is the baseline for the next end.
				return Ok(if had_baseline {
					AfterEnd::StillRunning
				} else {
					AfterEnd::Restarted
				});
			}
			if tokio::time::Instant::now() >= deadline {
				return Ok(AfterEnd::Stopped);
			}
			tokio::time::sleep(RESTART_POLL).await;
		}
	}

	async fn follow_stream(
		&self,
		prefix: &str,
		cname: &str,
		timestamps: bool,
		no_log_prefix: bool,
		since: Option<&str>,
	) -> StreamEnd {
		// The libpod `/logs` endpoint always frames its body with 8-byte
		// multiplexed headers (stdout/stderr channel byte + payload length +
		// payload), including for containers started with a TTY; the raw path
		// is reserved for hijacked attach/exec streams, so no per-service TTY
		// check here.
		// A follow that starts again after a restart asks only for what the
		// container wrote from the moment its previous stream ended.
		let since_query = since
			.map(|at| format!("&since={}", urlencoded(at)))
			.unwrap_or_default();
		let path = format!(
			"{API_PREFIX}/containers/{}/logs?stdout=true&stderr=true&follow=true&timestamps={timestamps}{since_query}",
			urlencoded(cname),
		);
		let resp = match self.client.get_stream(&path).await {
			Ok(r) => r,
			Err(e) => {
				tracing::warn!("attach_logs {prefix}: {e}");
				return StreamEnd::Broke;
			}
		};
		let mut stream = crate::libpod::parse_multiplexed(resp.into_body());
		let mut printer = ChunkPrinter::new(prefix).plain(no_log_prefix);
		while let Some(msg) = stream.next().await {
			match msg {
				// A write that fails for a reason other than a closed pipe means
				// the output cannot be delivered: the stream ends here rather
				// than looping over a sink that will not take the bytes.
				Ok(LogOutput::StdOut { message }) => {
					if printer.stdout(&message).is_err() {
						tracing::warn!("attach {prefix}: cannot write the output");
						return StreamEnd::Broke;
					}
				}
				Ok(LogOutput::StdErr { message }) => {
					if printer.stderr(&message).is_err() {
						tracing::warn!("attach {prefix}: cannot write the output");
						return StreamEnd::Broke;
					}
				}
				// An attach stream lives as long as its container and ends
				// when the container stops, so a lost chunked terminator is
				// indistinguishable at the transport layer from a real
				// mid-stream break (#1104). The container answers what the
				// transport cannot: still running means live output was
				// truncated.
				//
				// This arm used to discard the error without even a warning,
				// so `up` in the foreground could lose its connection to the
				// engine and still exit 0.
				Err(e) => {
					let _ = printer.finish();
					let kind = e.stream_end_kind();
					let still_running = self.container_still_running(cname).await;
					if super::super::stream_broke_mid_output(still_running) {
						tracing::warn!(
							"attach {prefix}: stream ended while the container was \
							 still running [{kind}]: {e}"
						);
						return StreamEnd::Broke;
					}
					tracing::warn!(
						"attach {prefix}: stream ended as the container stopped [{kind}]"
					);
					return StreamEnd::ContainerStopped;
				}
			}
		}
		let _ = printer.finish();
		// Clean end of the stream: the container stopped and the transport
		// delivered its terminator.
		StreamEnd::ContainerStopped
	}
}

/// Whether the restart policy of a container that has just stopped asks Podman
/// to start it again. `on-failure` does so only after a non-zero exit.
fn restart_requested(info: &ContainerInspect) -> bool {
	let policy = info
		.host_config
		.as_ref()
		.and_then(|host| host.restart_policy.as_ref())
		.and_then(|policy| policy.name.as_deref());
	match policy {
		Some("always" | "unless-stopped") => true,
		Some("on-failure") => info.state.as_ref().and_then(|s| s.exit_code).unwrap_or(0) != 0,
		_ => false,
	}
}

/// The wall clock as an RFC 3339 stamp in UTC, with nanoseconds: the form
/// libpod's `since` takes. The client reaches the daemon over a Unix socket on
/// the same host, so both read one clock.
fn now_stamp() -> String {
	let now = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.unwrap_or_default();
	let secs = i64::try_from(now.as_secs()).unwrap_or(i64::MAX);
	let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
	let (year, month, day) = crate::timestamp::civil_from_days(days);
	format!(
		"{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:09}Z",
		rem / 3600,
		rem % 3600 / 60,
		rem % 60,
		now.subsec_nanos()
	)
}

#[cfg(test)]
#[path = "follow_tests.rs"]
mod tests;
