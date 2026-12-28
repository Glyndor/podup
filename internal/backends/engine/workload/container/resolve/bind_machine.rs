//! Translation of bind sources to the path the Podman machine sees.

use std::path::Path;

use crate::error::{ComposeError, Result};
use crate::host_path::{host_of_machine_path, machine_path, PathStyle};
use crate::libpod::error::PodmanError;
use crate::libpod::types::container::Mount;

use super::resolve_bind_source;

/// Resolve every bind mount's source against `base_dir` and translate it to the
/// path inside the Podman machine (`C:\work` becomes `/mnt/c/work` on Windows).
/// A source that cannot be translated is refused here, before anything is
/// created.
pub(crate) fn translate_bind_sources(
	mounts: &mut [Mount],
	service_name: &str,
	base_dir: &Path,
) -> Result<()> {
	for m in mounts.iter_mut().filter(|m| m.mount_type == "bind") {
		if let Some(src) = m.source.take() {
			let host = resolve_bind_source(&src, base_dir);
			let checked = match unknown_home_refusal(&host, PathStyle::host()) {
				Some(why) => Err(why),
				None => machine_path(&host, PathStyle::host()),
			};
			let machine = checked.map_err(|why| {
				ComposeError::Unsupported(format!(
					"service '{service_name}' bind source {src:?}: {why}"
				))
			})?;
			m.source = Some(machine);
		}
	}
	Ok(())
}

/// The refusal of a `~` bind source on Windows, where the home folder is not
/// known, so it cannot be expanded. `None` for every other source.
fn unknown_home_refusal(host: &str, style: PathStyle) -> Option<String> {
	let home_path = host == "~" || host.starts_with("~/") || host.starts_with(r"~\");
	(style == PathStyle::Windows && home_path)
		.then(|| "the home folder is not known, so ~ cannot be expanded".to_string())
}

/// Add to a create error the place a missing bind source was looked for. The
/// error is returned unchanged unless Podman refused a bind source of this
/// service as missing, on Windows.
pub(crate) fn explain_create_error(
	err: PodmanError,
	machine_sources: &[String],
	style: PathStyle,
) -> ComposeError {
	let PodmanError::Api { status, message } = &err else {
		return ComposeError::Podman(err);
	};
	match missing_bind_sentence(message, machine_sources, style) {
		Some(sentence) => ComposeError::Podman(PodmanError::Api {
			status: *status,
			message: format!("{message}: {sentence}"),
		}),
		None => ComposeError::Podman(err),
	}
}

/// The sentence that says where a missing bind source was looked for. Podman
/// answers `statfs <path>: no such file or directory` for a source it cannot
/// find; `<path>` must be one of this service's translated sources.
pub(crate) fn missing_bind_sentence(
	message: &str,
	machine_sources: &[String],
	style: PathStyle,
) -> Option<String> {
	if style != PathStyle::Windows {
		return None;
	}
	let rest = message.split_once("statfs ")?.1;
	let (path, _) = rest.split_once(": no such file or directory")?;
	if !machine_sources.iter().any(|s| s == path) {
		return None;
	}
	if let Some(host) = host_of_machine_path(path) {
		return Some(format!(
			"the bind source is the Windows folder {host} (inside the Podman machine it is {path}), and the Podman machine does not show that folder: the drive may not be mounted in the Podman machine; make the drive available to the machine (podman machine inspect lists its volumes), check that the folder exists, then run again"
		));
	}
	path.starts_with('/').then(|| {
		format!(
			"the bind source {path} was looked for inside the Podman machine, not on the Windows disk; check that the path exists in the machine, or write a Windows path for a folder on the disk"
		)
	})
}

#[cfg(test)]
#[path = "bind_machine_tests.rs"]
mod tests;
