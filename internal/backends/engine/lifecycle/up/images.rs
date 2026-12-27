//! Deciding which image a service runs, and getting it there.
//!
//! Split out of `lifecycle/mod.rs` to keep that file within the source line limit.

use crate::compose::types::{ComposeFile, Service};
use crate::error::Result;

use crate::engine::lifecycle::Engine;

impl Engine {
	/// The options of the builds `up` runs: `--quiet-build` silences them.
	pub(in crate::backends::engine::lifecycle) fn up_build_options(
		&self,
	) -> crate::engine::BuildOptions {
		crate::engine::BuildOptions::default().with_quiet(self.quiet_build)
	}

	/// The image tag a service resolves to: its explicit `image:` when set,
	/// otherwise the tag its build produces (the project-scoped
	/// `{project}-{service}:latest`).
	///
	/// This is the name `up` checks for presence and the name `down --rmi local`
	/// removes, so both must agree on it; they used to compute it separately.
	pub(in crate::backends::engine::lifecycle) fn service_image_tag(
		&self,
		name: &str,
		service: &Service,
	) -> String {
		match &service.image {
			Some(image) => image.clone(),
			None => crate::engine::build::primary_build_tag(&self.project, name, None),
		}
	}

	/// Make the service's image available before its containers are created:
	/// build it, pull it, or leave the local one alone.
	///
	/// `policy_build` says whether a `pull_policy: build` on this service asks for
	/// a build here. `run` passes true, since nothing builds the service before it.
	/// `up` passes false: its build pass already built every such service, so the
	/// image is present by the time this runs and building again would repeat it.
	pub(in crate::backends::engine::lifecycle) async fn acquire_service_image(
		&self,
		name: &str,
		service: &Service,
		file: &ComposeFile,
		policy_build: bool,
	) -> Result<()> {
		// The same resolver as the pull itself: `--pull` first, then
		// `x-podman-autoupdate: registry` as `newer`, then `pull_policy:`, and a
		// typo'd value is rejected rather than read as `missing` (#1443, #1953).
		let policy = self.resolved_pull_policy(name, service)?;
		// Build when the service's image is not already there, which is what docker
		// compose does: `up` converges on the declared state and `--build` is the
		// flag that forces a rebuild. A `pull_policy: build` asks for a rebuild on
		// every run, unless a `--pull` override replaces that policy.
		//
		// Building unconditionally was worse than redundant. The rebuild runs
		// *with* the cache, so it can resolve to an older layer chain and retag
		// the image backwards, silently undoing a `podup build --no-cache` that
		// just ran. `build --no-cache && up -d`, the ordinary deploy shape, would
		// start the previous image. It also made `--build` look like a no-op,
		// since the default already always built.
		//
		// `--build` is handled before this by an inline build pass at the top of
		// `run_up` (#1700), so a forced rebuild has already happened and the
		// image is present by the time we get here. The `start_anchored` path
		// below is the missing-image case: an `up` without `--build` whose
		// image is absent from the host, built lazily on the `up` board.
		let policy_rebuild = policy_build
			&& service.pull_policy.as_deref() == Some("build")
			&& self.pull_policy_override.is_none();
		let needs_build = if service.build.is_some() && !self.no_build {
			policy_rebuild
				|| !self
					.image_present(&self.service_image_tag(name, service))
					.await
		} else {
			false
		};
		match (needs_build, policy) {
			(true, _) => {
				self.build_service(name, service, file, &self.up_build_options())
					.await?
			}
			// A service with a `build:` whose image is already present needs no
			// pull either; the local tag is the declared state.
			(false, _) if service.build.is_some() => {}
			(false, crate::engine::build::PullPolicy::Fixed("never")) => {}
			// Under `missing`, an image the prefetch stage already saw on this
			// host needs no request at all. Skipping only what was observed in
			// this invocation keeps the decision as fresh as the one the pull
			// itself would have made.
			(false, _) if self.image_already_seen_present(name, service)? => {}
			(false, _) => self.pull_image(name, service).await?,
		}
		Ok(())
	}

	/// Whether the prefetch stage observed this service's image present on the
	/// host during this invocation, making its pull a no-op worth skipping.
	///
	/// False for anything but a normalized `missing` policy: `always` and
	/// `newer` mean go to the registry, and widening this to them would bring
	/// back #1076, where a pull that failed was reported as success: libpod
	/// sends that failure as an in-band line on a 200, so no pull means no line
	/// to miss.
	///
	/// False for a service pinning `platform:`. The observation matched an image
	/// reference, which carries no architecture, so honouring it there could
	/// start the wrong variant.
	///
	/// Returns `Err` for an unrecognized `pull_policy:` so the bad value is
	/// reported rather than silently treated as `missing` (#1443).
	pub(super) fn image_already_seen_present(
		&self,
		service_name: &str,
		service: &Service,
	) -> Result<bool> {
		if service.platform.is_some() {
			return Ok(false);
		}
		// Resolved like the pull itself, so a presence record never stands in
		// for the registry check `x-podman-autoupdate: registry` asks for (#1953).
		if !matches!(
			self.resolved_pull_policy(service_name, service)?,
			crate::engine::build::PullPolicy::Fixed("missing")
		) {
			return Ok(false);
		}
		let Some(image) = service.image.as_deref() else {
			return Ok(false);
		};
		Ok(self
			.images_seen_present
			.lock()
			.map(|seen| seen.contains(image))
			.unwrap_or(false))
	}
}
