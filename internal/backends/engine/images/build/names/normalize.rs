//! Image-name normalisation for the libpod build path.
//!
//! The docker-compat build handler applied
//! [`NormalizeToDockerHub`](https://github.com/containers/podman/blob/v5.7.0/pkg/api/handlers/utils/images.go)
//! to every tag it forwarded to `POST /libpod/build` and
//! `POST /libpod/images/{}/tag`. On the libpod path that helper
//! short-circuits and returns the input unchanged, so the canonical
//! form the user used to see (a `docker.io/library/...` prefix on
//! every unqualified name) was lost. `podup build` that previously
//! produced `docker.io/library/proj-app:latest` started producing
//! `localhost/proj-app:latest` instead. Every build left a second
//! copy of the image behind, and `ps`/`images`/`events` listed the
//! wrong one.
//!
//! This module restores the helper's two-step contract with the
//! [`Engine::normalize_image_reference`] entry point:
//!
//! 1. Look the name up in local storage via
//!    `GET /libpod/images/{name}/json`. When the input resolves to
//!    a local image, return its canonical `RepoTags` entry that
//!    matches the input's repository and tag (the upstream helper returns the
//!    candidate resolved by the daemon, which carries the same
//!    shape).
//! 2. Otherwise apply the pure normalisation rule
//!    ([`crate::libpod::normalize::normalize_docker_reference`]).
//!
//! A pure helper sits next to the wire shape so the unit test can
//! pin the rule without a live socket. The wire-shape lookup is
//! async because it has to.

use crate::error::{ComposeError, Result};
use crate::libpod::types::image::ImageInspect;
use crate::libpod::{image_urlencoded, normalize::normalize_docker_reference, API_PREFIX};

use super::super::Engine;

impl Engine {
	/// Resolve `name` to the docker.io canonical form, falling back to the
	/// pure normalisation rule when no local image matches.
	///
	/// See module docs for why the libpod build path needs this: the
	/// docker-compat handler did it through `NormalizeToDockerHub`,
	/// which is gated by `IsLibpodRequest` and short-circuits on
	/// the libpod path.
	pub(in crate::backends::engine) async fn normalize_image_reference(
		&self,
		name: &str,
	) -> Result<String> {
		let path = format!("{API_PREFIX}/images/{}/json", image_urlencoded(name));
		match self.client.get_json::<ImageInspect>(&path).await {
			Ok(inspect) => {
				if let Some(matched) = match_repo_tag(&inspect.repo_tags, name) {
					return Ok(matched.to_string());
				}
			}
			Err(e) if e.is_status(404) => {}
			Err(e) => return Err(ComposeError::Podman(e)),
		}
		Ok(normalize_docker_reference(name))
	}
}

/// Pick the canonical `RepoTags` entry that matches `input`.
///
/// The daemon's `LookupImage` resolves a short name through
/// `registries.conf` and returns the canonical form. When that form
/// matches one of the local image's `RepoTags`, that entry is the
/// canonical name podup has to keep: the user tagged it themselves
/// and a fresh normalisation would land on a different name.
///
/// Preserve qualified references exactly. For short names, accept a
/// registry-resolved alias only for the same repository and tag. A name
/// without a tag means its `latest` tag, so it is matched as `<name>:latest`;
/// when no alias has that tag, the caller falls back to the pure normalisation.
fn match_repo_tag<'a>(repo_tags: &'a [String], input: &str) -> Option<&'a str> {
	let reference = if input
		.rsplit('/')
		.next()
		.is_some_and(|name| name.contains(':'))
	{
		input.to_string()
	} else {
		format!("{input}:latest")
	};
	let input = reference.as_str();
	let canonical = normalize_docker_reference(input);
	if canonical == input {
		return repo_tags
			.iter()
			.find(|tag| tag.as_str() == input)
			.map(String::as_str);
	}
	repo_tags
		.iter()
		.find(|tag| {
			tag.as_str() == canonical
				|| tag.split_once('/').is_some_and(|(registry, repository)| {
					(registry == "localhost" || registry.contains('.') || registry.contains(':'))
						&& repository == input
				})
		})
		.map(String::as_str)
}

#[cfg(test)]
#[path = "normalize_tests.rs"]
mod tests;
