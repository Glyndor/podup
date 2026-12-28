//! Whether a container podup generated for a sidecar (the ingress filter or
//! the egress proxy) is up after its start.
//!
//! The service that depends on a sidecar starts after it. A sidecar that exits
//! at once, or that restarts, would leave the service without its policy while
//! `up` still reported success. A sidecar that podup has just started is ready
//! when its own log says it listens (`"event":"listening"`, a top-level field
//! of a line written since its `State.StartedAt`). When that line cannot be
//! seen (logs turned off, or not readable) the sidecar must stay running, with
//! the restart count it had at the first look, for the stability window. A
//! sidecar that was already running before this command is accepted at once.
//! Every wait shares one deadline. Ordinary services are not checked.

use std::time::Duration;

use futures_util::StreamExt;
use tokio::time::Instant;

use super::stability::STABILITY_WINDOW;
use crate::compose::types::Service;
use crate::engine::Engine;
use crate::error::{ComposeError, Result};
use crate::libpod::types::container::ContainerInspect;
use crate::libpod::{parse_multiplexed, LogOutput, API_PREFIX};

/// How long podup waits, in all, for a generated sidecar to be ready after its start.
/// The wait for readiness ends at the bound; reading the reason may take one second more.
pub(crate) const SIDECAR_READY_BOUND: Duration = Duration::from_secs(10);

/// How often the state is read while waiting.
const POLL: Duration = Duration::from_millis(100);

/// The longest one readiness log read may take. A stalled read never holds up
/// the state reads, and never runs past the deadline.
const LOG_PROBE: Duration = Duration::from_millis(500);

/// The last log lines shown with a sidecar that did not start.
const TAIL_LINES: usize = 5;

/// Bytes of log read, so one very long line cannot grow the wait or the tail.
const LOG_BYTES: usize = 64 * 1024;

/// The least time the failure tail is given, even when the deadline has passed.
const TAIL_FLOOR: Duration = Duration::from_secs(1);

/// Whether the container was started by this command or was already running.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::backends::engine) enum Origin {
	/// Started by this command: its own log and window decide.
	StartedNow,
	/// Running before this command, and not started again by it: accepted at once.
	AlreadyRunning,
}

/// What one read of a sidecar's state says.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Verdict {
	/// Running, with no restart since the first look.
	Ready,
	/// It will not stay up; the reason is shown to the user.
	Failed(String),
	/// Not running yet.
	Pending,
}

/// Classifies one inspect against the restart count of the first look. Kept
/// apart from the socket so the rules are tested on their own.
pub(crate) fn judge(info: &ContainerInspect, first_restarts: i64) -> Verdict {
	let restarts = info.restart_count.unwrap_or(0);
	let state = info.state.as_ref();
	let status = state.and_then(|s| s.status.as_deref()).unwrap_or("");
	match status {
		"running" if restarts > first_restarts => Verdict::Failed(format!(
			"it was restarted {} time(s) while it was checked",
			restarts - first_restarts
		)),
		"running" => Verdict::Ready,
		"exited" | "stopped" | "dead" | "restarting" => {
			let code = state.and_then(|s| s.exit_code).unwrap_or(0);
			Verdict::Failed(format!("it is {status} (exit code {code})"))
		}
		_ => Verdict::Pending,
	}
}

/// The file to look at for a sidecar, or `None` for an ordinary service.
pub(crate) fn sidecar_hint(service: &Service) -> Option<&'static str> {
	if service.unknown.contains_key(crate::compose::ingress::MARK) {
		Some("the policy file named by x-podup-ingress")
	} else if service.unknown.contains_key(crate::compose::egress::MARK) {
		Some("the rules named by x-podup-egress")
	} else {
		None
	}
}

/// Whether a log text has a line whose top-level `event` is `listening`.
fn listening_seen(text: &str) -> bool {
	text.lines().any(|line| {
		serde_json::from_str::<serde_json::Value>(line)
			.is_ok_and(|v| v.get("event").and_then(serde_json::Value::as_str) == Some("listening"))
	})
}

/// Makes a log line safe to show: control characters are escaped.
fn escaped(line: &str) -> String {
	let mut out = String::new();
	for c in line.chars() {
		if c.is_control() {
			out.extend(c.escape_default());
		} else {
			out.push(c);
		}
	}
	out
}

fn logs_path(container: &str, query: &str) -> String {
	format!(
		"{API_PREFIX}/containers/{}/logs?stdout=true&stderr=true{query}",
		crate::libpod::urlencoded(container)
	)
}

impl Engine {
	/// The one check every path that starts a container runs after its start:
	/// a generated sidecar is waited for, anything else passes at once.
	pub(in crate::backends::engine) async fn settle_sidecar(
		&self,
		container: &str,
		service: &Service,
		origin: Origin,
	) -> Result<()> {
		self.settle_sidecar_within(container, service, origin, SIDECAR_READY_BOUND)
			.await
	}

	/// [`Self::settle_sidecar`] with the bound given by the caller, so the rule
	/// can be tested without waiting the production bound.
	pub(in crate::backends::engine) async fn settle_sidecar_within(
		&self,
		container: &str,
		service: &Service,
		origin: Origin,
		bound: Duration,
	) -> Result<()> {
		match sidecar_hint(service) {
			Some(hint) => {
				self.await_sidecar_ready(container, hint, origin, bound)
					.await
			}
			None => Ok(()),
		}
	}

	async fn inspect(&self, container: &str) -> Result<ContainerInspect> {
		let path = format!(
			"{API_PREFIX}/containers/{}/json",
			crate::libpod::urlencoded(container)
		);
		self.client
			.get_json(&path)
			.await
			.map_err(ComposeError::Podman)
	}

	/// Waits until the sidecar `container` is ready, or fails with its reason
	/// and the last lines it logged. Every inspect, log read and sleep is bound
	/// by the one `deadline`; a state read after it is not a success.
	/// Every success is decided by an inspect made after all the evidence it
	/// uses, before the deadline.
	async fn await_sidecar_ready(
		&self,
		container: &str,
		hint: &str,
		origin: Origin,
		bound: Duration,
	) -> Result<()> {
		let deadline = Instant::now() + bound;
		let not_ready = || ComposeError::SidecarNotReady {
			container: container.to_string(),
			seconds: bound.as_secs(),
		};
		let mut first_restarts: Option<i64> = None;
		let mut window_from: Option<Instant> = None;
		// The start time of the sidecar whose listening log was read; the next
		// inspect must show the same start before readiness is accepted.
		let mut listening_since: Option<String> = None;
		loop {
			let read_began = Instant::now();
			let info = match tokio::time::timeout_at(deadline, self.inspect(container)).await {
				Ok(Ok(info)) => info,
				Ok(Err(ComposeError::Podman(e))) if e.is_status(404) => {
					let reason = "it no longer exists".to_string();
					return Err(self.not_started(container, reason, hint, deadline).await);
				}
				Ok(Err(e)) => return Err(e),
				Err(_) => return Err(not_ready()),
			};
			let observed = Instant::now();
			let first = *first_restarts.get_or_insert(info.restart_count.unwrap_or(0));
			let verdict = judge(&info, first);
			if let Verdict::Failed(reason) = verdict {
				return Err(self.not_started(container, reason, hint, deadline).await);
			}
			if observed >= deadline {
				return Err(not_ready());
			}
			if verdict == Verdict::Ready {
				if origin == Origin::AlreadyRunning {
					return Ok(());
				}
				// Listening was logged for this start, and this inspect came after
				// that log read and still shows the same start.
				if listening_since.as_deref().is_some_and(|since| {
					info.state.as_ref().and_then(|s| s.started_at.as_deref()) == Some(since)
				}) {
					return Ok(());
				}
				// The window starts at the first running observation. Fallback
				// readiness needs a state read that began after the window ended.
				let from = *window_from.get_or_insert(observed);
				if read_began.saturating_duration_since(from) >= STABILITY_WINDOW {
					return Ok(());
				}
				if self.listening_logged(container, &info, deadline).await
					&& Instant::now() < deadline
				{
					// The log is evidence, not the verdict: the next inspect decides.
					listening_since = info.state.as_ref().and_then(|s| s.started_at.clone());
					continue;
				}
			}
			let now = Instant::now();
			if now >= deadline {
				return Err(not_ready());
			}
			tokio::time::sleep(POLL.min(deadline - now)).await;
		}
	}

	/// Whether the log written since the sidecar's start says it listens. False
	/// when the start time is unknown, the log is off or unreadable, or the
	/// deadline has passed.
	async fn listening_logged(
		&self,
		container: &str,
		info: &ContainerInspect,
		deadline: Instant,
	) -> bool {
		let Some(since) = info.state.as_ref().and_then(|s| s.started_at.as_deref()) else {
			return false;
		};
		let query = format!("&since={}", crate::libpod::urlencoded(since));
		let limit = deadline
			.saturating_duration_since(Instant::now())
			.min(LOG_PROBE);
		self.collect_log(&logs_path(container, &query), limit)
			.await
			.is_some_and(|text| listening_seen(&text))
	}

	/// Fails a sidecar that will not stay up, with the last lines it logged. The
	/// tail gets what is left of the deadline, with a floor, and never hides the
	/// failure: an empty tail is shown when the log cannot be read in time.
	async fn not_started(
		&self,
		container: &str,
		reason: String,
		hint: &str,
		deadline: Instant,
	) -> ComposeError {
		let limit = deadline
			.saturating_duration_since(Instant::now())
			.max(TAIL_FLOOR);
		let path = logs_path(container, &format!("&tail={TAIL_LINES}"));
		let text = self.collect_log(&path, limit).await.unwrap_or_default();
		let lines: Vec<String> = text.lines().map(escaped).collect();
		let tail = lines[lines.len().saturating_sub(TAIL_LINES)..].to_vec();
		ComposeError::SidecarNotStarted {
			container: container.to_string(),
			reason,
			tail,
			hint: hint.to_string(),
		}
	}

	/// The text of a log read, cut at [`LOG_BYTES`]; `None` when it cannot be
	/// read within `limit`.
	async fn collect_log(&self, path: &str, limit: Duration) -> Option<String> {
		let read = async {
			let resp = self.client.get_stream(path).await.ok()?;
			let mut frames = parse_multiplexed(resp.into_body());
			let mut text = String::new();
			while let Some(frame) = frames.next().await {
				match frame.ok()? {
					LogOutput::StdOut { message } | LogOutput::StdErr { message } => {
						text.push_str(&String::from_utf8_lossy(&message));
					}
				}
				if text.len() > LOG_BYTES {
					break;
				}
			}
			Some(text)
		};
		tokio::time::timeout(limit, read).await.ok().flatten()
	}
}

#[cfg(test)]
#[path = "sidecar_tests.rs"]
mod tests;
