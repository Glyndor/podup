//! When rootless Podman has no unused IDs left for a generated service, I give
//! that service a block of IDs of its own and create it once more with an
//! explicit map. A user's own `userns_mode: auto` service is never retried: it
//! gets the cause in its error instead.

use sha2::{Digest, Sha256};

use super::host::info::Info;
use crate::backends::engine::Engine;
use crate::compose::sidecar::ids::{is_generated_sidecar, SIDECAR_ID_RANGE};
use crate::compose::types::Service;
use crate::libpod::types::container::{IdMappingOptions, Namespace};
use crate::libpod::PodmanError;

/// The number of IDs in the block a generated service is given.
const BLOCK: u32 = SIDECAR_ID_RANGE;

/// The text Podman answers with when the user namespace has no unused IDs left.
const NO_UNUSED_IDS: &str = "not enough unused IDs in user namespace";

/// What a user's own `userns_mode: auto` service is told when it hits the same error.
const KEEP_ID_ADVICE: &str = "a container with userns_mode: keep-id takes the whole ID range, also when it is stopped; give that container keep-id:size=65536, or remove it";

/// The first ID of the block for `name` inside a range of `unused_total` IDs, and
/// the last one. `unused_total` already leaves out the root entry, so a range of
/// exactly `BLOCK` IDs holds one block. `None` when it holds no whole block.
fn block_for(name: &str, unused_total: u64) -> Option<(u32, u32)> {
	let blocks = unused_total / u64::from(BLOCK);
	if blocks == 0 {
		return None;
	}
	let first = 1 + u64::from(BLOCK) * (name_hash(name) % blocks);
	let last = first + u64::from(BLOCK) - 1;
	Some((u32::try_from(first).ok()?, u32::try_from(last).ok()?))
}

/// A stable number for a container name: the first eight bytes of its SHA-256.
fn name_hash(name: &str) -> u64 {
	let digest = Sha256::digest(name.as_bytes());
	let mut bytes = [0u8; 8];
	bytes.copy_from_slice(&digest[..8]);
	u64::from_be_bytes(bytes)
}

impl Engine {
	/// I create the container, and when it hits the missing-IDs error I retry it
	/// once with a block of IDs of its own, if the service and host allow it.
	pub(super) async fn create_with_id_range<S: serde::Serialize>(
		&self,
		service_name: &str,
		service: &Service,
		create_name: &str,
		spec: &S,
		expected_hash: Option<&str>,
		image: &str,
	) -> Result<serde_json::Value, PodmanError> {
		let error = match self
			.create_surviving_timeout(create_name, spec, expected_hash, image)
			.await
		{
			Ok(created) => return Ok(created),
			Err(error) => error,
		};
		let message = match &error {
			PodmanError::Api {
				status: 500,
				message,
			} if message.contains(NO_UNUSED_IDS) => message.clone(),
			_ => return Err(error),
		};
		if !is_generated_sidecar(service) {
			if service
				.userns_mode
				.as_deref()
				.is_some_and(|mode| mode.starts_with("auto"))
			{
				return Err(PodmanError::Api {
					status: 500,
					message: format!("{message}. {KEEP_ID_ADVICE}"),
				});
			}
			return Err(error);
		}
		let Some(info) = self.host_info().await.filter(|info| info.rootless()) else {
			return Err(error);
		};
		let Some((base, last)) = block_for_info(create_name, &info) else {
			return Err(error);
		};
		tracing::warn!(
			"service '{service_name}': Podman has no unused block of IDs for it, so podup gives it IDs {base}-{last} of your range; another container may use the same IDs"
		);
		let mut body = serde_json::to_value(spec).map_err(PodmanError::Json)?;
		let Some(object) = body.as_object_mut() else {
			return Err(error);
		};
		object.insert(
			"userns".into(),
			serde_json::to_value(Namespace::new("private")).map_err(PodmanError::Json)?,
		);
		object.insert(
			"idmappings".into(),
			serde_json::to_value(IdMappingOptions::explicit(base, BLOCK))
				.map_err(PodmanError::Json)?,
		);
		self.create_surviving_timeout(create_name, &body, expected_hash, image)
			.await
	}
}

/// The block for a container name on this host, from the smaller of its UID and GID ranges.
fn block_for_info(name: &str, info: &Info) -> Option<(u32, u32)> {
	block_for(name, info.unused_id_total())
}

#[cfg(all(test, unix))]
#[path = "id_range_tests.rs"]
mod tests;
