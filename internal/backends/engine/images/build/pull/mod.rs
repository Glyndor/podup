//! Image pull from a registry (the non-build half of image acquisition).

use futures_util::StreamExt;
use tracing::debug;

use std::collections::{HashMap, HashSet};

use crate::compose::dependencies::effective_depends_on;
use crate::compose::types::{ComposeFile, Service};
use crate::error::{ComposeError, Result};
use crate::libpod::types::image::ImagePullProgress;
use crate::libpod::{image_urlencoded, API_PREFIX};

use crate::engine::Engine;

mod idle;
mod images;
mod interval;
mod options;
mod policy;
mod progress;
mod standalone;

pub use options::PullOptions;
pub(crate) use policy::{
	is_time_based_pull_policy, pull_policy_checked, pull_policy_warning, validate_pull_fields,
	validate_pull_fields_uninterpolated, PullPolicy,
};
use progress::{stderr_supports_live, PullStreamProgress};

/// Lets the fuzz harness behind `test-helpers` reach the interval parser, which
/// is private to this module otherwise.
#[cfg(feature = "test-helpers")]
pub(crate) use interval::parse_duration as fuzz_parse_interval;

/// Upper bound on how many distinct images a standalone `pull` fetches
/// concurrently. Mirrors the lifecycle level fan-out's own concurrency cap: a
/// compose file with many distinct images must not open an unbounded number
/// of simultaneous pull streams against the Podman socket.
const MAX_PULL_CONCURRENCY: usize = 16;

/// Run `futs` concurrently, capped at `limit` in flight at once. Unlike the
/// lifecycle fan-out's `join_bounded`, callers here have no use for
/// input-order results (the outcomes are reduced into an image-keyed map
/// right after), so this stays a plain bounded join.
async fn bounded_join_all<F, T>(futs: impl IntoIterator<Item = F>, limit: usize) -> Vec<T>
where
	F: std::future::Future<Output = T>,
{
	futures_util::stream::iter(futs)
		.buffer_unordered(limit)
		.collect()
		.await
}

/// What determines one actual pull request: the image reference, the resolved
/// pull policy (the `--pull` override applied ahead of the service's own
/// `pull_policy:`), and the platform. The dedup key of a standalone pull.
type PullKey<'a> = (&'a str, PullPolicy, Option<&'a str>);

impl Engine {
	/// Pull images for all services that declare an `image:` key, concurrently.
	pub async fn pull(&self, file: &ComposeFile) -> Result<()> {
		self.pull_services(file, &[]).await
	}

	/// Pull images for the named services (or every service when `services` is
	/// empty), matching `docker compose pull [SERVICE...]`.
	pub async fn pull_services(&self, file: &ComposeFile, services: &[String]) -> Result<()> {
		self.pull_services_with_options(file, services, PullOptions::default())
			.await
	}

	/// Pull service images with `docker compose pull` options:
	/// `--include-deps` (also pull each named service's transitive
	/// `depends_on`) and `--ignore-pull-failures` (warn and continue instead of
	/// aborting on the first failure). The `--policy` override is applied via
	/// the engine's pull-policy override (see [`Engine::with_up_overrides`]).
	///
	/// Services that agree on every field that shapes the actual pull
	/// request (the image reference, the *resolved* pull policy with the
	/// override applied, and the platform) pull it once, not once per service. Two
	/// services naming the same image but differing on the resolved policy
	/// or the platform each get their own pull, so per-service intent (e.g.
	/// one `never`, one `always`) is never silently collapsed onto whichever
	/// service happens to come first in the file. The actual pull is
	/// deduplicated by that key, dispatched with bounded concurrency, and
	/// each service still gets its own present/error report derived from its
	/// key's single shared outcome.
	pub async fn pull_services_with_options(
		&self,
		file: &ComposeFile,
		services: &[String],
		opts: PullOptions,
	) -> Result<()> {
		self.pull_preflight(file)?;
		// Reject unknown service names up front, matching `docker compose pull`
		// (and `logs`), rather than silently doing nothing.
		for name in services {
			if !file.services.contains_key(name) {
				return Err(ComposeError::ServiceNotFound(name.clone()));
			}
		}

		// `--include-deps` widens the explicit service list to its transitive
		// depends_on closure; an empty list already means "every service".
		let wanted: Option<HashSet<String>> = match (services.is_empty(), opts.include_deps) {
			(true, _) => None,
			(false, true) => Some(pull_dep_closure(file, services)),
			(false, false) => Some(services.iter().cloned().collect()),
		};

		// Every service this pull pass covers, in file order, kept so the
		// per-service reporting loop below stays deterministic, paired with
		// the key that determines its actual pull request: the image
		// reference, the *resolved* pull policy (the `--pull` override
		// applied ahead of the service's own `pull_policy:`, see
		// `resolved_pull_policy`), and the platform. Resolved once here so
		// the dedup step below and the final reporting loop agree on exactly
		// the same value instead of recomputing it (and re-warning on an
		// unrecognized policy) twice.
		let candidates: Vec<(&str, &Service, PullKey)> = file
			.services
			.iter()
			.filter(|(name, s)| {
				s.image.is_some()
					&& !(opts.ignore_buildable && s.build.is_some())
					&& wanted
						.as_ref()
						.is_none_or(|set| set.contains(name.as_str()))
			})
			// A typo'd `pull_policy:` would otherwise be dropped silently here
			// and then the per-service `pull_image` would fail downstream
			// with the same error, N times. Resolve once and let the
			// offending value short-circuit the whole batch (#1369).
			//
			// Collect into `Result`: the previous `.expect` here assumed the
			// `up` path had already rejected an unknown value, but standalone
			// `pull` never reaches `pull_image` before this dedup, so the
			// invariant was false and the binary panicked on every typo
			// (#1450).
			.map(|(name, s)| {
				let image = s.image.as_deref().unwrap_or_default();
				let policy = self.resolved_standalone_pull_policy(name.as_str(), s)?;
				let key = (image, policy, s.platform.as_deref());
				Ok((name.as_str(), s, key))
			})
			.collect::<Result<Vec<_>>>()?;

		// Seed the board with every distinct image this pass will fetch, before
		// the first `Pulling` line. The set is knowable exactly here: it is the
		// same `candidates` the dedup below works from, and every progress event
		// on this path fires once its own pull is over. Two services naming the
		// same image share one row, since the row is the image.
		let mut images: Vec<String> = Vec::new();
		for (_, _, key) in &candidates {
			if !images.iter().any(|seen| seen == key.0) {
				images.push(key.0.to_string());
			}
		}
		crate::ui::progress::begin(
			images
				.into_iter()
				.map(|image| (crate::ui::progress::Kind::Image, image)),
		);
		let outcome = self.pull_candidates(&candidates, opts).await;
		// Close the board on every exit, the way `run_up` does: the live region
		// hides the cursor, so an early return through it would leave the
		// terminal without a caret. `end` is idempotent.
		crate::ui::progress::end();
		outcome
	}

	/// Issue the deduplicated pulls for `candidates` and report each service's
	/// outcome. Split out of [`Self::pull_services_with_options`] so the board
	/// opened over the image set has exactly one exit to close on.
	async fn pull_candidates<'a>(
		&self,
		candidates: &[(&'a str, &'a Service, PullKey<'a>)],
		opts: PullOptions,
	) -> Result<()> {
		// Dedup by that key: 50 services agreeing on image, resolved policy
		// and platform must issue one pull, not 50. Two services naming the
		// same image with a different resolved policy or platform get their
		// own key, and so their own pull; one representative service per
		// unique key is enough to issue it.
		let mut representative: HashMap<PullKey<'a>, &'a Service> = HashMap::new();
		for (_, service, key) in candidates {
			representative.entry(*key).or_insert(service);
		}

		// Pull each unique key once, bounded, and record its outcome: the
		// same present/error pair the per-service loop used to compute for
		// itself, now shared by every service that agrees on image, resolved
		// policy and platform.
		let futs = representative.into_iter().map(|(key, service)| async move {
			// The libpod pull stream reports failure as an in-band progress
			// line, so `pull_image` returns Ok even when the pull failed;
			// confirm the image actually landed in local storage. Keep the
			// real transport error (e.g. socket unreachable) so a failed pull
			// surfaces the underlying cause rather than a generic message.
			// The policy was already resolved while building `candidates`, so
			// reuse it here instead of letting `pull_image` resolve (and
			// potentially re-warn about) it a second time.
			let pull_err = self
				.pull_image_with_policy(service, key.1, self.quiet_pull)
				.await
				.err()
				.map(|e| e.to_string());
			let present = self.image_present(key.0).await;
			(key, present, pull_err)
		});
		let outcomes: HashMap<PullKey, (bool, Option<String>)> =
			bounded_join_all(futs, MAX_PULL_CONCURRENCY)
				.await
				.into_iter()
				.map(|(key, present, err)| (key, (present, err)))
				.collect();

		for (name, _service, key) in candidates {
			let image = key.0;
			let (present, pull_err) = outcomes.get(key).cloned().unwrap_or((false, None));
			// Presence alone is not success. A stale copy of the image already in
			// local storage makes the probe pass while the pull actually failed,
			// so `pull` against an unreachable registry exited 0 and reported
			// nothing, the same way `up --pull always` did (#1076). The pull
			// having reported an error is decisive; the probe only covers the
			// case where it reported nothing and the image still is not there.
			if present && pull_err.is_none() {
				continue;
			}
			if opts.ignore_failures {
				match &pull_err {
					Some(e) => tracing::warn!(
						"pull {name} ({}) failed, ignored: {e}",
						crate::errors::redact::redact_label(image)
					),
					None => tracing::warn!(
						"pull {name} ({}) failed, ignored",
						crate::errors::redact::redact_label(image)
					),
				}
			} else {
				let detail = pull_err.map(|e| format!(": {e}")).unwrap_or_default();
				return Err(ComposeError::ImagePull(format!(
					"{image} for service {name}{detail}"
				)));
			}
		}
		Ok(())
	}

	pub(in crate::backends::engine) async fn pull_image(
		&self,
		service_name: &str,
		service: &Service,
	) -> Result<()> {
		let pull_policy = self.resolved_pull_policy(service_name, service)?;
		self.pull_image_with_policy(service, pull_policy, self.quiet_pull)
			.await
	}

	/// [`Self::pull_image`] with no user-facing progress, whatever `--quiet-pull`
	/// says.
	///
	/// For the `up` prefetch, which only warms the cache: `up_one_service`'s own
	/// pull is the authoritative one, and reporting from both is what printed
	/// `Pulling` twice per image on `up` while a standalone `pull` printed it
	/// once.
	pub(in crate::backends::engine) async fn pull_image_quietly(
		&self,
		service_name: &str,
		service: &Service,
	) -> Result<()> {
		let pull_policy = self.resolved_pull_policy(service_name, service)?;
		self.pull_image_with_policy(service, pull_policy, true)
			.await
	}

	/// Resolve the effective libpod pull policy for `service`: the
	/// engine-wide `--pull` override ([`Engine::with_up_overrides`]) takes
	/// precedence over the service's own `pull_policy:`, and an unrecognized
	/// value is rejected via [`pull_policy_checked`]. Shared by
	/// [`Self::pull_image`] and by the standalone-pull fan-out's dedup key
	/// ([`Self::pull_services_with_options`]), so both agree on exactly the
	/// same resolved value: an override collapses the dedup (every service
	/// resolves to the same policy), while differing per-service policies
	/// (no override set) keep it split.
	///
	/// A service declaring `x-podman-autoupdate: registry` resolves to
	/// `newer` when no `--pull` override is in effect, the extension's
	/// whole point is to check the registry on every `up`. The CLI
	/// override wins, because that is what `--pull` is for.
	///
	/// Every pull decision on `up` goes through here too. When the prefetch
	/// and the per-service decision read `--pull` and `pull_policy:` on their
	/// own, the extension never reached them and a warm cache skipped the
	/// registry (#1953).
	pub(in crate::backends::engine) fn resolved_pull_policy(
		&self,
		service_name: &str,
		service: &Service,
	) -> Result<PullPolicy> {
		pull_policy_checked(
			service.pull_policy.as_deref(),
			service_name,
			service.pull_refresh_after.as_deref(),
		)?;
		if self.pull_policy_override.is_none() {
			if let Ok(Some(crate::compose::types::AutoUpdate::Registry)) =
				service.podman_autoupdate()
			{
				// The extension wins over `pull_policy:`, but a typo there must
				// still be reported rather than hidden behind it (#1443).
				if service.pull_policy.is_some() {
					pull_policy_checked(service.pull_policy.as_deref(), service_name, None)?;
				}
				return Ok(PullPolicy::Fixed("newer"));
			}
		}
		let requested = self
			.pull_policy_override
			.as_deref()
			.or(service.pull_policy.as_deref());
		// Validate the service interval above even when the override replaces its policy.
		let refresh_after = match self.pull_policy_override {
			None => service.pull_refresh_after.as_deref(),
			Some(_) => None,
		};
		pull_policy_checked(requested, service_name, refresh_after)
	}

	/// Issue the actual pull request for `service` against an
	/// already-resolved `pull_policy` (see [`Self::resolved_pull_policy`]).
	/// Split out of [`Self::pull_image`] so the standalone-pull fan-out,
	/// which must resolve the policy anyway to compute its dedup key, can
	/// reuse that value instead of resolving (and potentially re-warning
	/// about an unrecognized one) a second time.
	async fn pull_image_with_policy(
		&self,
		service: &Service,
		pull_policy: PullPolicy,
		quiet: bool,
	) -> Result<()> {
		let image = match &service.image {
			Some(img) => img.clone(),
			None => return Ok(()),
		};
		let idle_timeout = idle::pull_idle_timeout()?;

		// Through the progress layer, not a bare `eprintln!`. This was the one
		// user-facing line in the binary that bypassed `ui` entirely, so it
		// ignored `PROGRESS_ENABLED` and an embedder that asked podup to stay
		// silent got it anyway, and there was never a matching `Pulled`, so a
		// pull that finished looked exactly like one that hung.
		if quiet {
			debug!("pulling {}", crate::errors::redact::redact_label(&image));
		} else {
			crate::ui::progress::start("Image", &image, "Pulling");
		}

		let mut query = format!(
			"reference={}&policy={}",
			image_urlencoded(&image),
			pull_policy.libpod()
		);
		if let Some(platform) = &service.platform {
			query.push_str(
				&crate::backends::engine::images::platform::Platform::parse(platform).pull_query(),
			);
		}

		let path = format!("{API_PREFIX}/images/pull?{query}");
		let resp = self
			.client
			.post_empty_stream(&path)
			.await
			.map_err(ComposeError::Podman)?;
		let mut stream = crate::libpod::types::stream::parse_json_lines_with_idle_timeout::<
			ImagePullProgress,
			_,
		>(resp.into_body(), idle_timeout);

		// Gate the per-blob `start` calls on the same condition the live region
		// itself is gated on (#1674). The plain sink writes one line per `start`,
		// which would put ` Image <ref>  Pulling 1/4` lines into a CI log that
		// only ever wanted ` Image <ref>  Pulling` and ` Image <ref>  Pulled`.
		// Reading the predicate through `stderr_colored()` keeps the production
		// decision and the gate here in sync: coloured-on-tty gets the moving
		// row, everything else stays a single line.
		let live_verb = !quiet && stderr_supports_live();

		// libpod reports a failed pull as an in-band `error` line on a 200
		// response, not as an HTTP status, so the first one has to be kept and
		// returned. It used to be warned about and dropped, which made every
		// caller believe the pull had succeeded.
		//
		// A parser or transport error cannot prove completion, even if a stale
		// copy of the image is already present in local storage.
		let mut pull_err: Option<String> = None;
		let mut progress = PullStreamProgress::new();
		while let Some(result) = stream.next().await {
			match result {
				Ok(progress_line) => {
					if !progress_line.stream.is_empty() {
						debug!("{}", progress_line.stream.trim_end());
						// `observe` returns `Some(verb)` only for the line
						// shapes that imply a row transition (`Copying blob`,
						// `Copying config`); everything else is debug-only.
						if let Some(verb) = progress.observe(&progress_line.stream) {
							if live_verb {
								crate::ui::progress::start("Image", &image, &verb);
							}
						}
					}
					if !progress_line.error.is_empty() {
						// Reported once, by the error this pull returns (or by
						// the `--ignore-pull-failures` warning); warning here too
						// printed every failure twice.
						debug!("pull error: {}", progress_line.error);
						pull_err.get_or_insert_with(|| progress_line.error.clone());
					}
				}
				Err(e) => {
					if !quiet {
						crate::ui::progress_line("Image", &image, "Failed");
					}
					return Err(ComposeError::Podman(e));
				}
			}
		}

		match pull_err {
			Some(e) => {
				// Close the row before returning: an unfinished `start` on the
				// failure path leaves the live board spinning on `Pulling` forever
				// even though the operation is over (#1347).
				if !quiet {
					crate::ui::progress_line("Image", &image, "Failed");
				}
				Err(ComposeError::ImagePull(format!("{image}: {e}")))
			}
			None => {
				if !quiet {
					crate::ui::progress_line("Image", &image, "Pulled");
				}
				Ok(())
			}
		}
	}
}

/// The transitive `depends_on` closure of `services` (including the services
/// themselves), for `pull --include-deps` and `build --with-dependencies`.
pub(in crate::backends::engine::images::build) fn pull_dep_closure(
	file: &ComposeFile,
	services: &[String],
) -> HashSet<String> {
	let mut set = HashSet::new();
	let mut stack: Vec<String> = services.to_vec();
	while let Some(name) = stack.pop() {
		if !set.insert(name.clone()) {
			continue;
		}
		if let Some(svc) = file.services.get(&name) {
			let deps = effective_depends_on(svc, &file.services);
			for dep in deps.service_names() {
				if !set.contains(&dep) {
					stack.push(dep);
				}
			}
		}
	}
	set
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod pull_tests;

#[cfg(test)]
mod pull_typo_tests;

#[cfg(all(test, unix))]
mod pull_board_tests;
