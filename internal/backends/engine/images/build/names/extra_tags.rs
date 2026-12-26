//! Apply `build.tags` aliases to a freshly built image.
//!
//! Split out of `service/mod.rs` so the dispatching loop there stays under
//! the source-line limit. The companion to
//! [`super::super::Engine::build_service`]: called once a build has produced
//! its primary tag and needs every other `build.tags` entry attached
//! to the same image.

use crate::compose::types::BuildConfig;
use crate::error::{ComposeError, Result};
use crate::libpod::API_PREFIX;
use crate::libpod::{image_urlencoded, urlencoded};

use super::super::Engine;

impl Engine {
	/// Apply any `build.tags` aliases to the freshly built image.
	///
	/// `tag` is the un-normalised primary (what the print paths and the
	/// `up` board row carry); the comparison against each `build.tags`
	/// entry skips the alias that is the same un-normalised name.
	/// `wire_tag` is the docker.io canonical form the build produced
	/// (and the one `/libpod/images/{}/tag` actually has on disk), so
	/// it is what the source-side path of the POST carries.
	///
	/// Without the two-argument split the loop would either skip the
	/// wrong alias (comparing the normalised wire_tag against the
	/// un-normalised `build.tags` entry) or POST against an image the
	/// daemon does not have (the un-normalised primary as the source
	/// while the build landed under the normalised name).
	pub(in crate::backends::engine) async fn apply_extra_tags(
		&self,
		build: &BuildConfig,
		tag: &str,
		wire_tag: &str,
	) -> Result<()> {
		for extra_tag in build.tags() {
			if extra_tag == tag {
				continue;
			}
			// The destination tag goes through the same docker.io
			// canonical form the compat build handler applied via
			// `NormalizeToDockerHub`. The libpod `/images/{}/tag`
			// endpoint accepts any name but stores the image under
			// whatever `repo:tag` it was given, so the only way to
			// keep an unqualified `proj-extra:1` on the docker.io
			// canonical form is to expand it here, before the POST.
			let normalized = self.normalize_image_reference(extra_tag).await?;
			// A `:` is the tag separator only when no `/` follows it; otherwise it
			// is the port of a registry host, as in `localhost:5000/app`.
			let (repo, tag_str) = match normalized.rsplit_once(':') {
				Some((r, t)) if !t.contains('/') => (r.to_string(), t.to_string()),
				_ => (normalized.clone(), "latest".to_string()),
			};
			let encoded_source = image_urlencoded(wire_tag);
			let tag_path = format!(
				"{API_PREFIX}/images/{encoded_source}/tag?repo={}&tag={}",
				image_urlencoded(&repo),
				urlencoded(&tag_str),
			);
			// Returning () here meant `build` could not report a failed tag at
			// all: it exited 0 with the requested tags missing.
			self.client
				.post_empty_ok(&tag_path)
				.await
				.map_err(ComposeError::Podman)?;
		}
		Ok(())
	}
}

#[cfg(all(test, unix))]
#[path = "extra_tags_tests.rs"]
mod tests;
