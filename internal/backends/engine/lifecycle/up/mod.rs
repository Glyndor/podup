//! `up` orchestration: validate, build the resource set, walk the dependency
//! levels. Split out of [`crate::engine::lifecycle`] so the orchestrator stays under the
//! 400-line ceiling while the lifecycle's other commands (`down`, `run`,
//! `start`, …) stay close to their dedicated helpers.

mod egress_scope;
mod images;
mod left_created;
mod no_deps_proxy;
mod pod_gate;
mod prefetch;
mod preflight;
mod readiness;
mod restart_dependents;
mod schedule;
mod up_one;

// The fake Podman it talks to is a Unix socket server.
#[cfg(all(test, unix))]
mod option_tests;

#[cfg(test)]
mod restart_dependents_tests;

use std::collections::{HashMap, HashSet};

use crate::compose::types::ComposeFile;
use crate::error::Result;

use crate::libpod::API_PREFIX;
use crate::ui::progress::Kind;

use crate::engine::project::profiles::{active_profiles_set, enabled_profile_services};
use crate::engine::Engine;

impl Engine {
	/// Start services with explicit options. When `no_recreate` is true, running containers are left untouched. On partial failure, staging directories are cleaned up.
	///
	/// `build` is the CLI `--build` flag: when set, every service with a
	/// `build:` block is built before the network/volume/container stages run,
	/// inside the same `up` board (`#1700`). The image rows are seeded at the
	/// top so the build verb appears above the container rows that depend on
	/// it.
	// Mirrors the flags of `up`, which the CLI and the tests pass positionally.
	#[allow(clippy::too_many_arguments)]
	pub async fn up_with_options(
		&self,
		file: &ComposeFile,
		_detach: bool,
		active_profiles: &[String],
		target_services: &[String],
		no_recreate: bool,
		force_recreate: bool,
		no_deps: bool,
		build: bool,
	) -> Result<()> {
		self.run_up(
			file,
			active_profiles,
			target_services,
			no_recreate,
			force_recreate,
			no_deps,
			true,
			build,
		)
		.await
	}

	/// Create containers for services without starting them (docker compose
	/// `create`). Shares the `up` path with `start = false`: images are built/
	/// pulled and containers created, but never started, and no `depends_on`
	/// waits or `post_start` hooks run (nothing is running to gate on).
	pub async fn create_with_options(
		&self,
		file: &ComposeFile,
		active_profiles: &[String],
		target_services: &[String],
		no_recreate: bool,
		force_recreate: bool,
		no_deps: bool,
	) -> Result<()> {
		self.create_with_build(
			file,
			active_profiles,
			target_services,
			no_recreate,
			force_recreate,
			no_deps,
			false,
		)
		.await
	}

	/// [`Self::create_with_options`] that also honours `--build`: the images of
	/// the services with a `build:` block are rebuilt before their containers
	/// are created, as `up --build` does.
	// The booleans are the flags of `up --no-start`; a struct would only rename the list.
	#[allow(clippy::too_many_arguments)]
	pub async fn create_with_build(
		&self,
		file: &ComposeFile,
		active_profiles: &[String],
		target_services: &[String],
		no_recreate: bool,
		force_recreate: bool,
		no_deps: bool,
		build: bool,
	) -> Result<()> {
		self.run_up(
			file,
			active_profiles,
			target_services,
			no_recreate,
			force_recreate,
			no_deps,
			false,
			build,
		)
		.await
	}

	// The shared body of `up` and `create`; the booleans are those commands' flags.
	// An error that leaves anonymous volumes without a container says where they
	// are, and an interrupt says the same while they are.
	#[allow(clippy::too_many_arguments)]
	pub(crate) async fn run_up(
		&self,
		file: &ComposeFile,
		active_profiles: &[String],
		target_services: &[String],
		no_recreate: bool,
		force_recreate: bool,
		no_deps: bool,
		start: bool,
		build: bool,
	) -> Result<()> {
		let result = self
			.run_up_body(
				file,
				active_profiles,
				target_services,
				no_recreate,
				force_recreate,
				no_deps,
				start,
				build,
			)
			.await;
		match result {
			Ok(()) => {
				self.announce_pod_handover();
				Ok(())
			}
			Err(error) => {
				self.prune_pod_handover().await;
				// The error keeps its own kind; the notice is printed on its own line.
				if let Some(notice) = self.pending_volumes_notice() {
					self.announce_pod_handover();
					tracing::warn!("{notice}");
				}
				Err(error)
			}
		}
	}

	#[allow(clippy::too_many_arguments)]
	async fn run_up_body(
		&self,
		file: &ComposeFile,
		active_profiles: &[String],
		target_services: &[String],
		no_recreate: bool,
		force_recreate: bool,
		no_deps: bool,
		start: bool,
		build: bool,
	) -> Result<()> {
		// The addresses of `tcp:` names are looked up here, for this run only:
		// `config` and the hashes of the file never see them.
		let mut resolved = file.clone();
		let active = active_profiles_set(active_profiles);
		let enabled = enabled_profile_services(file, &active, target_services);
		// Only the services this run starts, and the owners of the proxies it starts, are
		// resolved: another service's name is not this run's business.
		let started =
			crate::engine::lifecycle::targets::expand_targets(file, target_services, no_deps);
		let scope = egress_scope::resolution_scope(file, &enabled, started.as_ref());
		crate::compose::resolve_egress_targets_for(&mut resolved, &scope).await?;
		let file = &resolved;
		// `--no-deps` starts the services named without their dependencies, so a
		// declaring service would start while its proxy is not running.
		if no_deps {
			if let Some(set) = &started {
				self.refuse_no_deps_without_proxy(file, set).await?;
			}
		}
		self.pull_preflight(file)?;
		self.warn_if_project_used_elsewhere().await;
		let result = async {
			// Reject any volume/network/container name Podman's regex would refuse
			// before issuing a single create, so a bad name surfaces as a clear
			// client-side error (not an opaque HTTP 500) with nothing created.
			self.validate_object_names(file)?;
			// When `x-podman-pod: true` is set, refuse any compose shape the
			// pod cannot honour (divergent networks, duplicate host ports, …)
			// with a message naming the offending service and key, before any
			// resource has been created.
			if file
				.podman_pod()
				.map_err(crate::error::ComposeError::Unsupported)?
			{
				crate::engine::pod::validate_pod_or_refuse(file)
					.map_err(crate::error::ComposeError::Unsupported)?;
			}

			let levels = crate::compose::resolve_levels(file)?;
			let active = active_profiles_set(active_profiles);
			// Which services this `up`/`create` should start. A profiled service
			// that an active service depends on is implicitly activated here,
			// the same set `config` reports, so `up` never leaves a started
			// service with an unsatisfied (never-created) dependency.
			let enabled = enabled_profile_services(file, &active, target_services);
			// Nothing to start is a usage error, as in docker compose's
			// `no service selected`, rather than a silent success.
			if enabled.is_empty() && file.jobs.is_empty() {
				return Err(crate::error::ComposeError::Invalid(
					"no service selected: the compose file has no services, or every one is behind an inactive profile"
						.to_string(),
				));
			}

			// Validate every `--scale SERVICE=N` override against the file before
			// doing any work: an override naming a service the compose file does
			// not define is a user error, not a silent no-op (the standalone
			// `scale` subcommand already rejects it, so the `up` path must too).
			for svc in self.scale_overrides.keys() {
				if !file.services.contains_key(svc) {
					return Err(crate::error::ComposeError::ServiceNotFound(svc.clone()));
				}
			}

			// Reject unknown service names before doing any work, so `up`/`create`
			// of a bogus service errors instead of exiting 0 as a silent no-op.
			crate::engine::lifecycle::targets::validate_targets(file, target_services)?;
			let target_set =
				crate::engine::lifecycle::targets::expand_targets(file, target_services, no_deps);

			// Pre-validate every enabled service's libpod-validated fields up
			// front, so a rejected value (e.g. `pid: "evil"`, `ipc: "bogus"`)
			// fails `up` before any network, volume, secret, pod or
			// container is created (#1867). The validator is the same
			// `pre_validate_spec` the per-service `create_and_start` calls;
			// running it here for the whole project means a project-level
			// resource (the project network created by `create_networks`
			// below) cannot outlive a failed `up`. A per-service check
			// interleaved with creation gets the two-service case wrong:
			// the first service's network would be created and then the
			// second service would be rejected, leaving the first network
			// on the host with no project to remove it.
			for (name, service) in &file.services {
				if !enabled.contains(name) {
					continue;
				}
				crate::libpod::validate::pre_validate_spec(name, service)?;
			}

			// And that no two of them resolve to the same container name, before
			// the first create of either.
			self.check_distinct_container_names(file, &enabled)?;
			// And that the environment of each can be read.
			self.check_env_files(file, &enabled, &target_set, start)?;

			// Prefetch the project's containers once (instead of one API call per
			// replica): which names already exist, and for each the facts
			// that decide whether it is kept or replaced (see
			// [`crate::engine::lifecycle::ExistingContainer`]).
			//
			// Fetched on the `--force-recreate` path too. Neither fact is
			// consulted there, but membership is what tells the progress stream
			// that a container was replaced rather than created (#1619), and a
			// forced recreate is exactly the case where that word matters.
			// The project's first listing: the containers as they were before this run
			// touched anything, by id. The cascade restarts only what was there before.
			let (mut existing, first_ids): (
				HashMap<String, crate::engine::lifecycle::ExistingContainer>,
				HashSet<String>,
			) = {
				let path = format!(
					"{API_PREFIX}/containers/json?all=true&filters={}",
					self.project_label_filter_encoded(),
				);
				let entries = self
					.client
					.get_json::<Vec<crate::libpod::types::container::ContainerListEntry>>(&path)
					.await
					.map_err(crate::error::ComposeError::Podman)?;
				let first_ids = entries.iter().map(|entry| entry.id.clone()).collect();
				(
					crate::engine::lifecycle::ExistingContainer::snapshot(&entries),
					first_ids,
				)
			};

			// `x-podman-pod: true` makes the project's containers members of one
			// pod. A stale pod is replaced only by a run that creates again every
			// service that has a container in it, so that is checked here, before
			// the networks, volumes and images below are touched.
			let pod_enabled = file
				.podman_pod()
				.map_err(crate::error::ComposeError::Unsupported)?;
			let pod_parsed_ports: Vec<Vec<crate::ports::ParsedPort>> = if pod_enabled {
				file.services
					.values()
					.map(|s| crate::ports::parse_ports(&s.ports))
					.collect::<crate::error::Result<Vec<_>>>()?
			} else {
				Vec::new()
			};
			let creates: HashSet<String> = enabled
				.iter()
				.filter(|name| {
					target_set
						.as_ref()
						.is_none_or(|set| set.contains(name.as_str()))
				})
				.cloned()
				.collect();
			// With `x-podman-pod` off, a pod that still holds the project's containers
			// is removed below, under the same rule.
			let pod_removed_when_off = if pod_enabled {
				self.guard_stale_pod(file, &pod_parsed_ports, &creates, &existing, no_recreate)
					.await?;
				false
			} else {
				self.guard_pod_removal(file, &creates, &existing, no_recreate)
					.await?
			};

			// Seed the board before any work starts. This is the whole point of
			// the phase: the resource set is knowable here, since `levels` is already
			// resolved above, and the networks and volumes come straight off the
			// compose file, while every progress event in the tree fires once
			// its work is already over. A board grown from those events would be
			// a transcript with extra steps.
			let mut resources = self.up_resources(file, &enabled, &target_set);
			// `up --build` shares one board with the build phase (#1700): the
			// image rows are seeded at the top, in `build_all`'s order, so they
			// read as the prerequisite of the network/container rows that
			// follow. The loop runs below, inside this same `up` board, so the
			// build's `Building`/`Built` verbs land on the same rows the rest
			// of `up` is drawing on.
			let build_names = if !self.no_build {
				// `--build` rebuilds every service with a `build:` block;
				// `pull_policy: build` makes the service its own rebuild flag.
				crate::engine::build::order_context_builds(
					file,
					&up_build_targets(
						file,
						&enabled,
						&target_set,
						build,
						self.pull_policy_override.is_none(),
					),
				)?
			} else {
				Vec::new()
			};
			let image_tags = crate::engine::build::build_image_tags(self, file, &build_names);
			if !image_tags.is_empty() {
				let image_rows = image_tags
					.iter()
					.cloned()
					.map(|tag| (Kind::Image, tag))
					.collect::<Vec<_>>();
				resources.splice(0..0, image_rows);
			}
			crate::ui::progress::begin(resources);

			// Run the build inline on the same board, right after seeding. A
			// failed build fails `up` the way a failed network create does
			// today: the `?` propagates, the outer `end` still runs, the
			// board closes once. The build itself is unchanged: same requests,
			// same `Building n/m` verbs, same folded tail and failure replay
			// as a standalone `build`. Only the surrounding board is now the
			// one `up` already opened.
			if !build_names.is_empty() {
				self.build_images_in_session(file, &build_names, &self.up_build_options())
					.await?;
			}

			self.create_networks(file).await?;
			self.create_volumes(file).await?;
			// Pre-create the union of inline secrets/configs once, before the
			// concurrent per-level start loop, so two services in the same level
			// can't race the non-atomic delete-then-create of a shared name.
			self.create_project_secrets(file).await?;

			// Ensure the pod exists and matches the current hash before any
			// container joins it. A stale pod was checked above, so a recreate
			// here is one that every service with a container creates again.
			// A recreated pod took its member containers with it, so the list
			// above no longer describes anything; the loop below would otherwise
			// keep or start containers that are gone.
			if pod_enabled {
				if self.ensure_pod(file, &pod_parsed_ports).await? {
					existing.clear();
				}
			} else if pod_removed_when_off {
				// The members go with the pod, so the loop below creates them again
				// outside it. Containers that are not in the pod stay in the list.
				self.remove_pod().await?;
				self.announce_pod_handover();
				existing.retain(|_, c| c.pod_name != self.project);
			}

			// Best-effort: warm the image cache for every service this pass will
			// pull, concurrently, before the per-level walk below serializes a
			// level-2+ service's image acquisition behind the level-1 barrier.
			// A prefetch I/O miss is never fatal: `up_one_service`'s own pull
			// below is still authoritative and the only path that can fail `up`
			// on a transport / registry error. A configuration error (an
			// unrecognized `pull_policy:`) does propagate: it is reported here
			// so the operator sees it, not a silent wrong image (#1443).
			self.prefetch_images(file, &enabled, &target_set).await?;

			// Start each dependency level in turn; services within a level have
			// no `depends_on` relationship to each other (guaranteed by the
			// layering), so they start concurrently. The barrier between levels
			// preserves ordering and `service_healthy`/`service_completed`
			// semantics: a level only begins once the previous one is up.
			// One shared healthcheck poller per waited-on container, so several
			// dependents in a level don't each run the same container's healthcheck.
			let readiness = self.build_readiness_map(file, &enabled, &target_set, start);

			let started = self
				.start_services_by_dependency(
				&levels,
				file,
				&enabled,
				&target_set,
				target_services,
				&existing,
				no_recreate,
				force_recreate,
				start,
				&readiness,
			)
			.await;
			let actions = match started {
				Ok(actions) => actions,
				Err(failure) => {
					// The services that finished are still replaced or kept, so their
					// dependents restart as on the success path. The original error is
					// what `up` returns: a failure of that restart only warns.
					if start {
						if let Err(e) = self
							.restart_replaced_dependents(
								file,
								&failure.finished,
								&enabled,
								no_deps,
								target_services,
												&first_ids,
							)
							.await
						{
							tracing::warn!("restart of dependents after a failed start: {e}");
						}
					}
					return Err(failure.error);
				}
			};

			// Reconcile surplus replicas for every enabled service, against the
			// count `resolve_replicas` gives it: a `--scale` override, else the
			// file's `scale:`/`deploy.replicas`, else one. Replica naming is
			// suffixed (`svc-N`), so lowering the count, on the command line or
			// in the file, would otherwise leave the higher-numbered containers
			// running (e.g. `up --scale web=3` then `up --scale web=1`, or
			// `scale: 3` edited to `scale: 1`). Create (above) and this prune
			// read the same count, so they always agree on one target. Keyed off
			// live container names inside `remove_surplus_replicas`, this is the
			// same reconciliation the `scale` subcommand relies on.
			for (svc, service) in &file.services {
				if !enabled.contains(svc) {
					continue;
				}
				if let Some(set) = &target_set {
					if !set.contains(svc) {
						continue;
					}
				}
				let target = self.resolve_replicas(svc, service) as u32;
				// Pass the bulk snapshot fetched at the top of `run_up`. The
				// filtered list is rebuilt from `existing` here rather than
				// issuing a per-service `/containers/json` against the
				// already-fetched data set (#1747): the bulk list is the same
				// shape, has the names we want, and avoiding one round trip per
				// service turns a 10-service reconciliation into one rather
				// than 11 GETs.
				self.remove_surplus_replicas(svc, service, target, &existing)
					.await?;
			}

			// The dependencies are up and settled, so a dependent that declares
			// `restart: true` on a container this run replaced is restarted now,
			// as `restart` would. Only `up` (not `create`) starts anything.
			if start {
				self.restart_replaced_dependents(
					file,
					&actions,

					&enabled,
					no_deps,
					target_services,
					&first_ids,
				)
					.await?;
			}

			Ok(())
		}
		.await;

		// Close the board on every exit, not just the happy one: the region
		// hides the cursor, and a `?` that returned early through the block
		// above would otherwise leave the terminal without a caret. `end` is
		// idempotent and a no-op when no board was opened.
		crate::ui::progress::end();

		// A service cancelled while its `pre_start` ran, because a sibling failed,
		// left a removal of its init container running in the background. The
		// error is about to end the process, so wait for the removal first, and
		// after the board is closed so a slow daemon does not leave the terminal
		// frozen with the cursor hidden while this waits.
		self.client.drain_init_cleanups().await;

		// A failed run keeps the containers it created. Naming the ones that
		// never started is the difference between "the run failed" and "half
		// the project is up".
		// A dry-run client refused every mutating request, so it created
		// nothing and there is nothing of ours to name.
		// A run that was asked not to start anything leaves every container in
		// `created` on purpose, so there is nothing to report there.
		if result.is_err() && start && !self.client.is_dry_run() {
			if let Some(note) = left_created::left_created_note(&self.created_not_started().await) {
				tracing::warn!("{note}");
			}
		}

		result
	}
}

/// The services `up --build` should build, in the order `build_all` would
/// iterate them. Filters the file's services through the same profile and
/// target checks the rest of the `up` walk applies (`#1700`), then keeps
/// only those that have a `build:` block. With no explicit targets and no
/// active target set, that is every service with `build:` in the file.
/// The same "build every service with `build:`" rule the standalone `build`
/// command follows when called without arguments.
fn up_build_targets(
	file: &crate::compose::types::ComposeFile,
	enabled: &std::collections::HashSet<String>,
	target_set: &Option<std::collections::HashSet<String>>,
	build_all: bool,
	policy_build_applies: bool,
) -> Vec<String> {
	file.services
		.iter()
		.filter(|(name, service)| {
			if service.build.is_none() {
				return false;
			}
			// Without `--build`, only a service whose `pull_policy` is `build`
			// is rebuilt; an explicit `--pull` replaces that policy.
			if !build_all
				&& !(policy_build_applies && service.pull_policy.as_deref() == Some("build"))
			{
				return false;
			}
			if !enabled.contains(*name) {
				return false;
			}
			if let Some(set) = target_set {
				if !set.contains(*name) {
					return false;
				}
			}
			true
		})
		.map(|(name, _)| name.clone())
		.collect()
}

#[cfg(test)]
mod tests;
