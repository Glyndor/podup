//! After a run's output stream breaks, whether the command ended or was cut short.

use std::time::Duration;

use tokio::time::Instant;

use crate::engine::Engine;

/// Pause between two questions about the container's state.
const SETTLE_INTERVAL: Duration = Duration::from_millis(50);
/// How long the state is asked about before a container that still runs is
/// taken to have been cut short.
const SETTLE_LIMIT: Duration = Duration::from_secs(3);

impl Engine {
	/// Whether `container_name` still runs once its output stream has broken.
	///
	/// Measured on Podman: when a command ends with its input still unread, the
	/// attach connection is reset before the container's state changes to stopped,
	/// so one question straight after the break can answer "running" for a command
	/// that has already ended. The state is therefore asked again every
	/// `SETTLE_INTERVAL`, for at most `SETTLE_LIMIT`. The first answer that says
	/// stopped (or gone) settles it. Still running at the limit gives `Some(true)`,
	/// and an unreadable state gives `None`, which the caller reads as a break.
	pub(super) async fn still_running_after_break(&self, container_name: &str) -> Option<bool> {
		let deadline = Instant::now() + SETTLE_LIMIT;
		loop {
			let answer = self.container_still_running(container_name).await;
			if answer == Some(false) || Instant::now() >= deadline {
				return answer;
			}
			tokio::time::sleep(SETTLE_INTERVAL).await;
		}
	}
}

#[cfg(all(test, unix))]
#[path = "settle_tests.rs"]
mod tests;
