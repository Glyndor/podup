//! Forwarding the signals a one-off `run` receives to its container, and the
//! outcome of a run whose create failed under a signal.

use std::collections::VecDeque;
use std::future::Future;
use std::time::Duration;

use crate::engine::Engine;
use crate::error::{ComposeError, Result};
use crate::libpod::API_PREFIX;
use crate::ui::progress::{Delegation, Stop};

/// How often a signal that could not be delivered to the container is tried
/// again: the container exists before it can be signalled.
const SIGNAL_RETRY_EVERY: Duration = Duration::from_millis(100);

/// How many times a signal that the engine answers with an error other than
/// "not running" is passed on before podup gives it up and says so.
pub(super) const SIGNAL_MAX_FAILURES: u32 = 20;

impl Engine {
	/// Drive `session` to its end, passing every signal `signals` receives to
	/// `container`, in the order they arrived: a signal is passed on before the next
	/// one, and one the engine has not taken yet waits for it. A signal still
	/// undelivered when the session ends replaces its result with the status of the
	/// last of them, unless the session failed.
	pub(super) async fn forward_signals<T>(
		&self,
		container: &str,
		signals: &mut Delegation,
		session: impl Future<Output = Result<T>>,
	) -> Result<T> {
		tokio::pin!(session);
		let mut undelivered: VecDeque<Stop> = VecDeque::new();
		let mut failures = 0;
		let result = loop {
			tokio::select! {
				result = &mut session => break result,
				stop = signals.recv() => undelivered.push_back(stop),
				() = tokio::time::sleep(SIGNAL_RETRY_EVERY), if !undelivered.is_empty() => {}
			}
			if let Some(stop) = undelivered.front().copied() {
				if self.signal_container(container, stop, &mut failures).await {
					undelivered.pop_front();
					failures = 0;
				}
			}
		};
		match (result, undelivered.back().copied()) {
			(Ok(_) | Err(ComposeError::RunExited(_)), Some(stop)) => {
				Err(ComposeError::RunExited(stop.status().into()))
			}
			(result, _) => result,
		}
	}

	/// Send `stop` to `container`. `false` when the signal is still to be passed
	/// on: the container is not running yet, or the engine failed and the limit of
	/// tries is not reached. `true` once it is delivered or given up, and a
	/// give-up is said on the output.
	async fn signal_container(&self, container: &str, stop: Stop, failures: &mut u32) -> bool {
		let name = match stop {
			Stop::Interrupt => "SIGINT",
			Stop::Terminate => "SIGTERM",
		};
		let path = format!(
			"{API_PREFIX}/containers/{}/kill?signal={name}",
			crate::libpod::urlencoded(container),
		);
		match self.client.post_empty_ok(&path).await {
			Ok(()) => true,
			Err(e) if e.is_status(409) || e.is_status(404) => {
				tracing::debug!("run {container}: {name} not delivered ({e})");
				false
			}
			Err(e) => {
				*failures += 1;
				if *failures < SIGNAL_MAX_FAILURES {
					tracing::debug!("run {container}: {name} not passed on yet, trying again: {e}");
					return false;
				}
				tracing::warn!(
					"run {container}: {name} could not be passed on after {failures} tries, giving it up: {e}"
				);
				true
			}
		}
	}
}

/// The outcome of a one-off `run` whose container could not be created. A signal
/// that arrived during the create ends the run with its status, and the create's
/// error is printed, not lost; without a signal the error is the outcome.
pub(super) fn creation_error(error: ComposeError, signals: &mut Delegation) -> ComposeError {
	match signals.pending() {
		Some(stop) => {
			tracing::error!("{error}");
			ComposeError::RunExited(stop.status().into())
		}
		None => error,
	}
}
