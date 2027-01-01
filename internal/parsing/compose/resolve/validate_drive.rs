//! The short-form volume entries whose source starts with a drive letter, read
//! as the drive rule of the volume parser reads them.

use crate::compose::types::{ComposeFile, Service, VolumeMount};
use crate::error::{ComposeError, Result};

/// Check every short-form entry of `svc` whose source starts with a drive, as
/// [`check_drive_entry`] does. Run while loading, so such an entry is refused
/// before any container, network or volume is created. Undeclared volumes are
/// left to `validate_config`.
pub(super) fn check_service_drives(service: &str, file: &ComposeFile, svc: &Service) -> Result<()> {
	for mount in &svc.volumes {
		if let VolumeMount::Short(spec) = mount {
			check_drive_entry(service, file, spec)?;
		}
	}
	Ok(())
}

/// Check a short-form entry whose source starts with a drive, as the drive rule
/// of [`crate::host_path::volume_drive_len`] reads it. An entry with a drive and
/// no `:destination` is refused here, before any network or volume is created.
/// A one-letter volume that is also read as a drive gets a warning.
pub(super) fn check_drive_entry(service: &str, file: &ComposeFile, spec: &str) -> Result<()> {
	let drive = crate::host_path::volume_drive_len(spec);
	if drive == 0 {
		return Ok(());
	}
	if !spec[drive..].contains(':') {
		return Err(ComposeError::Unsupported(format!(
			"service '{}' volume '{}' has no destination; write the source, a colon and the \
			 path inside the container, such as '{}:/data'",
			crate::error::sanitize_name(service),
			crate::error::sanitize_name(spec),
			crate::error::sanitize_name(spec),
		)));
	}
	if let Some(letter) = spec.get(..1).filter(|l| file.volumes.contains_key(*l)) {
		tracing::warn!(
			"service '{}' volume '{}': '{}' is read as a drive letter, not as \
			 the volume of that name; write the long form (type: bind) to be sure",
			crate::error::sanitize_name(service),
			crate::error::sanitize_name(spec),
			crate::error::sanitize_name(letter)
		);
	}
	Ok(())
}
