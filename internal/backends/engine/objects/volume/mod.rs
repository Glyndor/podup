//! Volume creation and external-resource preflight.
//!
//! [`Engine::create_volumes`] pre-creates named volumes before containers start
//! and [`Engine::ensure_external_exists`] verifies declared external resources.
//! Secret/config materialisation lives in [`crate::engine::secrets`]; bind-string and
//! Mount-API helpers in [`crate::engine::volume_mounts`].

use std::collections::HashMap;

use crate::compose::types::ComposeFile;
use crate::error::{ComposeError, Result};
use crate::libpod::types::volume::VolumeCreateOptions;
use crate::libpod::{urlencoded, API_PREFIX};

use crate::engine::Engine;

mod list;
mod usage_json;
pub use list::{VolumesDisplayOptions, VolumesOptions};

impl Engine {
	/// Pre-create every declared (non-external) named volume before containers
	/// start, stamping each with the `podup.project` label and applying
	/// driver/driver-opts/label config. External volumes are verified to already
	/// exist instead. An already-exists conflict on re-`up` is treated as success
	/// (libpod returns 500, not 409, for an existing volume name).
	pub(in crate::backends::engine) async fn create_volumes(
		&self,
		file: &ComposeFile,
	) -> Result<()> {
		for (name, config) in &file.volumes {
			let external = config.as_ref().and_then(|c| c.external).unwrap_or(false);
			if external {
				let external_name = config
					.as_ref()
					.and_then(|c| c.name.as_deref())
					.unwrap_or(name);
				self.ensure_external_exists("volume", "volumes", external_name)
					.await?;
				continue;
			}

			let volume_name = config
				.as_ref()
				.and_then(|c| c.name.as_deref())
				.map(|s| s.to_string())
				.unwrap_or_else(|| format!("{}_{}", self.project, name));

			let mut labels: HashMap<String, String> = config
				.as_ref()
				.map(|c| c.labels.to_map())
				.unwrap_or_default();
			labels.insert("podup.project".to_string(), self.project.clone());
			labels.insert(
				crate::engine::objects::working_dir::WORKING_DIR_LABEL.to_string(),
				self.working_dir_label(),
			);

			let driver = config
				.as_ref()
				.and_then(|c| c.driver.clone())
				.unwrap_or_else(|| "local".into());

			let driver_opts: HashMap<String, String> = config
				.as_ref()
				.map(|c| c.driver_opts.clone())
				.unwrap_or_default();

			let options = VolumeCreateOptions {
				name: Some(volume_name.clone()),
				driver: Some(driver),
				driver_opts,
				labels,
			};

			crate::ui::progress::start("Volume", &volume_name, "Creating");
			match self
				.client
				.post_json::<_, serde_json::Value>(
					&format!("{API_PREFIX}/volumes/create"),
					&options,
				)
				.await
			{
				Ok(_) => crate::ui::progress_line("Volume", &volume_name, "Created"),
				// Podman's libpod volume-create returns 500 (not 409) for an
				// existing name; treat an already-exists conflict as success so a
				// re-`up` over an existing named volume stays idempotent. The
				// row still needs to close: without an explicit closing verb
				// the live board leaves it spinning on `Creating` (#1347).
				//
				// "Already exists" is success only for a volume this project owns.
				// A volume carrying another project's label, or none, is refused:
				// reusing it would let a later `down -v` delete data this project
				// never created.
				Err(ref e) if e.is_already_exists() => {
					let owner = self
						.object_owner("volumes", &volume_name, &["/Labels", "/labels"])
						.await?;
					if let Err(refused) = self.require_owned("volume", &volume_name, &owner) {
						crate::ui::progress_line("Volume", &volume_name, "Failed");
						return Err(refused);
					}
					// The volume is reused as it is; a setting the file gives differently
					// is reported, not applied.
					if let Err(e) = self
						.warn_volume_definition(&volume_name, config.as_ref())
						.await
					{
						crate::ui::progress_line("Volume", &volume_name, "Failed");
						return Err(e);
					}
					crate::ui::progress_line("Volume", &volume_name, "Exists");
				}
				Err(e) => return Err(ComposeError::Podman(e)),
			}
		}
		Ok(())
	}

	/// Verify an `external: true` resource (volume, network or secret) already
	/// exists on the host.
	///
	/// The compose spec requires podup to error when an external resource is
	/// declared but absent, rather than silently skipping it and letting
	/// containers fail later with an opaque mount/attach error.
	pub(in crate::backends::engine) async fn ensure_external_exists(
		&self,
		kind: &str,
		api_segment: &str,
		name: &str,
	) -> Result<()> {
		let path = format!("{API_PREFIX}/{api_segment}/{}/json", urlencoded(name));
		match self.client.get_json::<serde_json::Value>(&path).await {
			Ok(_) => Ok(()),
			Err(ref e) if e.is_status(404) => Err(ComposeError::ExternalNotFound(format!(
				"external {kind} \"{name}\" does not exist; create it before running"
			))),
			Err(e) => Err(ComposeError::Podman(e)),
		}
	}
}
