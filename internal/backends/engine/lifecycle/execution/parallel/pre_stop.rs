//! The `pre_stop` hooks of a service, run in a replica before it is stopped.

use crate::compose::types::LifecycleHook;
use crate::engine::Engine;

impl Engine {
	/// Run `hooks` inside `target`, in order, before the stop or restart signal.
	///
	/// Best effort, as for `down`: a hook that fails, or one that cannot run
	/// because the container is not running, is logged at debug level and the
	/// stop goes ahead. `target` is the ID of the snapshot when there is one, so
	/// the hook cannot reach a new container that reused the name.
	///
	/// `deadline` is one absolute deadline shared by all hooks of one container:
	/// each hook gets what is left of it, and a hook that finds nothing left is
	/// skipped with a warning. A hook past its budget is abandoned and the stop
	/// or restart goes on. `None` leaves the hooks uncapped.
	pub(in crate::backends::engine::lifecycle) async fn run_pre_stop(
		&self,
		name: &str,
		target: &str,
		hooks: &[LifecycleHook],
		deadline: Option<tokio::time::Instant>,
	) {
		for hook in hooks {
			let budget = match deadline {
				Some(deadline) => {
					let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
					if remaining.is_zero() {
						tracing::warn!(
							"pre_stop hook in {name} has no time left before the deadline; skipped"
						);
						continue;
					}
					Some(remaining)
				}
				None => None,
			};
			if let Err(e) = self.run_lifecycle_hook_within(target, hook, budget).await {
				tracing::debug!("pre_stop hook {name}: {e}");
			}
		}
	}
}
