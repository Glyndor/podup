//! Translation of bind sources to the path the Podman machine sees.

use std::path::Path;

use crate::error::{ComposeError, Result};
use crate::host_path::{machine_path, PathStyle};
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

#[cfg(test)]
#[path = "bind_machine_tests.rs"]
mod tests;
