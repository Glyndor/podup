//! The containers inside a pod, as the engine lists them: those of another
//! project or of none, and those of this project that the run does not account
//! for. A pod is removed with every container in it, so a pod that holds one of
//! them is not removed: `up` refuses to replace it and `down` leaves it in place.

use std::collections::HashMap;

use crate::engine::lifecycle::ExistingContainer;
use crate::error::{ComposeError, Result};
use crate::libpod::types::container::ContainerListEntry;
use crate::libpod::API_PREFIX;

use super::POD_PROJECT_LABEL;
use crate::engine::Engine;

impl Engine {
	/// The containers inside pod `pod`, the infrastructure container excluded, as
	/// `(name, project label)`; the label is empty when the container has none.
	async fn pod_members(&self, pod: &str) -> Result<Vec<(String, String)>> {
		let filter = serde_json::json!({ "pod": [pod] }).to_string();
		let path = format!(
			"{API_PREFIX}/containers/json?all=true&filters={}",
			crate::libpod::urlencoded(&filter),
		);
		let entries = match self.client.get_json::<Vec<ContainerListEntry>>(&path).await {
			Ok(entries) => entries,
			// A daemon with nothing to list may answer 404: that is no member.
			Err(e) if e.is_status(404) => return Ok(Vec::new()),
			Err(e) => return Err(ComposeError::Podman(e)),
		};
		let mut members: Vec<(String, String)> = entries
			.into_iter()
			.filter(|entry| entry.pod_name == pod && !entry.is_infra)
			.map(|entry| match entry.names.first() {
				Some(name) => {
					let project = entry
						.labels
						.get(POD_PROJECT_LABEL)
						.cloned()
						.unwrap_or_default();
					(name.trim_start_matches('/').to_string(), project)
				}
				// A container the listing gives no name is not one of ours, whatever
				// its labels say: it is refused with the members of other projects.
				None => (format!("unnamed container {}", entry.id), String::new()),
			})
			.collect();
		members.sort();
		Ok(members)
	}

	/// The members of the project's pod that the refusal names: each one that
	/// `accounted` does not accept, by name.
	async fn unaccounted_members(
		&self,
		accounted: impl Fn(&str, &str) -> bool,
	) -> Result<Vec<String>> {
		Ok(self
			.pod_members(&self.project)
			.await?
			.into_iter()
			.filter(|(name, project)| !accounted(name, project))
			.map(|(name, _)| name)
			.collect())
	}

	fn refuse_members(&self, members: &[String]) -> Result<()> {
		if members.is_empty() {
			return Ok(());
		}
		Err(ComposeError::Unsupported(format!(
			"pod \"{}\" holds {}, which {} not accounted for by this run: replacing or removing \
			 the pod would remove {} too. Remove {} by hand to let this project use its pod",
			self.project,
			members.join(", "),
			if members.len() == 1 { "is" } else { "are" },
			if members.len() == 1 { "it" } else { "them" },
			if members.len() == 1 { "it" } else { "them" },
		)))
	}

	/// Refuses when the project's pod holds a container that is not the project's.
	pub(crate) async fn refuse_foreign_members(&self) -> Result<()> {
		let project = self.project.clone();
		let foreign = self
			.unaccounted_members(|_, label| label == project)
			.await?;
		self.refuse_members(&foreign)
	}

	/// Refuses when the project's pod holds a container that is not the project's,
	/// or a container of the project that `known` (the listing of this run) does
	/// not hold: a container the listing misses is not removed unnamed.
	pub(crate) async fn refuse_unaccounted_members(
		&self,
		known: &HashMap<String, ExistingContainer>,
	) -> Result<()> {
		let project = self.project.clone();
		let missing = self
			.unaccounted_members(|name, label| label == project && known.contains_key(name))
			.await?;
		self.refuse_members(&missing)
	}

	/// The names of the containers in pod `pod` that are not this project's.
	pub(crate) async fn foreign_pod_members(&self, pod: &str) -> Result<Vec<String>> {
		Ok(self
			.pod_members(pod)
			.await?
			.into_iter()
			.filter(|(_, label)| label != &self.project)
			.map(|(name, _)| name)
			.collect())
	}
}
