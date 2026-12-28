//! The watch restart of one container, followed by the check every restart
//! path makes: a generated sidecar that does not come back up fails the action.

use crate::compose::types::ComposeFile;
use crate::error::Result;

use super::{Engine, RuleEntry};
use crate::backends::engine::workload::readiness::sidecar::Origin;

impl Engine {
	/// Restarts the container of `entry` with the grace its service declares,
	/// then settles it as `restart` does.
	pub(super) async fn watch_restart_settled(
		&self,
		file: &ComposeFile,
		entry: &RuleEntry,
	) -> Result<()> {
		self.watch_restart(
			&entry.container_name,
			self.watch_grace(file, &entry.service_name),
		)
		.await?;
		match file.services.get(&entry.service_name) {
			Some(service) => {
				self.settle_sidecar(&entry.container_name, service, Origin::StartedNow)
					.await
			}
			None => Ok(()),
		}
	}
}
