//! Per-service `up` orchestration: wait on `depends_on`, build/pull the
//! image, create/start each replica. Split out of [`crate::engine::lifecycle::up`] so the
//! dependency-level walker stays a short sequence and the per-service
//! helpers stay close to their dependencies (the readiness map, the
//! scale guards, the level parallel runner).

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use crate::compose::dependencies::effective_depends_on;
use crate::compose::types::{ComposeFile, ServiceCondition};
use crate::error::{ComposeError, Result};

use crate::engine::lifecycle::up::readiness::SharedReady;
use crate::engine::lifecycle::up::restart_dependents::ServiceOutcome;

/// What a service's replicas did in this run, as far as the cascade reads it:
/// whether the removal of one of its containers was issued. It is recorded when the
/// DELETE is issued, before the request is awaited, so a cancelled removal still
/// leaves the cause behind. The candidates for restart are not recorded: they follow
/// from the listings (see `dependents_to_restart`).
pub(crate) type Recorder = Mutex<ServiceOutcome>;

use crate::engine::container::{config_hash, Issued};
use crate::engine::Engine;

impl Engine {
	/// Bring up a single service: honor profile/target filters, wait on its
	/// `depends_on` conditions, build or pull the image, and create/start each
	/// replica (skipping containers that are unchanged unless `force_recreate`).
	/// Used by [`Engine::run_up`]; safe to run concurrently for services in
	/// the same dependency level (the `Engine` holds no per-call mutable
	/// state; the libpod client is connection-per-request).
	// The per-run state is passed as separate values; a struct would only rename the list.
	#[allow(clippy::too_many_arguments)]
	#[cfg(test)]
	pub(crate) async fn up_one_service(
		&self,
		name: &str,
		file: &ComposeFile,
		enabled: &HashSet<String>,
		target_set: &Option<HashSet<String>>,
		existing: &HashMap<String, crate::engine::lifecycle::ExistingContainer>,
		no_recreate: bool,
		force_recreate: bool,
		start: bool,
		readiness: &HashMap<String, SharedReady<'_>>,
	) -> Result<ServiceOutcome> {
		let (outcome, result) = self
			.up_one_service_recorded(
				name,
				file,
				enabled,
				target_set,
				existing,
				no_recreate,
				force_recreate,
				start,
				readiness,
				&Mutex::new(ServiceOutcome::default()),
			)
			.await;
		result.map(|()| outcome)
	}

	/// The service's work and the outcome of its completed replicas. The outcome
	/// is returned beside the result, so a failing replica or hook keeps what
	/// the others completed.
	// The per-run state is passed as separate values; a struct would only rename the list.
	#[allow(clippy::too_many_arguments)]
	pub(crate) async fn up_one_service_recorded(
		&self,
		name: &str,
		file: &ComposeFile,
		enabled: &HashSet<String>,
		target_set: &Option<HashSet<String>>,
		existing: &HashMap<String, crate::engine::lifecycle::ExistingContainer>,
		no_recreate: bool,
		force_recreate: bool,
		start: bool,
		readiness: &HashMap<String, SharedReady<'_>>,
		recorder: &Recorder,
	) -> (ServiceOutcome, Result<()>) {
		let result = async {
			if let Some(set) = target_set {
				if !set.contains(name) {
					return Ok(());
				}
			}
			let service = &file.services[name];

			if !enabled.contains(name) {
				tracing::debug!("skipping {name}: no active profile match");
				return Ok(());
			}

			// `create` (start = false) only builds the containers, so there is nothing
			// to gate on, so skip the `depends_on` readiness waits entirely.
			let deps = effective_depends_on(service, &file.services);
			for dep in deps.service_names().into_iter().filter(|_| start) {
				// Under `--no-deps` (and partial target lists) a dependency may have
				// been intentionally excluded from the started set. docker-compose
				// skips its readiness condition in that case; matching that avoids
				// waiting on (and 404-ing against) a container that was never
				// created.
				if !crate::engine::lifecycle::targets::in_started_set(target_set, &dep) {
					tracing::debug!("{dep} not in started target set; skipping {name} readiness wait");
					continue;
				}

				let condition = deps.condition_for(&dep);
				// `required: false` makes the dependency optional: a failed wait
				// must not abort `up`, matching docker-compose v2.
				let required = deps.required_for(&dep);
				let dep_service = match file.services.get(&dep) {
					Some(s) => s,
					None => continue,
				};
				if !enabled.contains(&dep) {
					continue;
				}
				// Every replica of the dependency is waited on, not just the first
				// one: a healthy first replica says nothing about the others. A
				// dependency scaled to zero has no container at all, so there is
				// nothing to wait for and no name to wait on either.
				let dep_containers = self.replica_names(&dep, dep_service);
				if dep_containers.is_empty() {
					tracing::debug!("{dep} has no replicas; skipping {name} readiness wait");
					continue;
				}

				for dep_container in &dep_containers {
					let wait = match condition {
						ServiceCondition::ServiceStarted => Ok(()),
						ServiceCondition::ServiceHealthy => {
							// Wait unless the healthcheck is explicitly disabled in
							// compose. With no compose healthcheck we still wait:
							// `wait_healthy` consults the container's effective
							// healthcheck, so image-inherited ones are honored and
							// the wait short-circuits when none exists.
							let disabled = dep_service
								.healthcheck
								.as_ref()
								.is_some_and(|h| h.is_disabled());
							if disabled {
								tracing::debug!(
									"{dep} healthcheck disabled; skipping service_healthy wait"
								);
								Ok(())
							} else {
								// Await the one shared poller for this container instead of
								// starting our own, so a container N services wait on has its
								// healthcheck run once per interval, not N times. Fall back to
								// a direct wait if the map somehow lacks this container.
								match readiness.get(dep_container) {
									Some(shared) => shared
										.clone()
										.await
										.map_err(|e| super::readiness::unshare_readiness_error(&e)),
									None => self.wait_healthy(dep_container, dep_service, None).await,
								}
							}
						}
						ServiceCondition::ServiceCompletedSuccessfully => {
							self.wait_completed(dep_container).await
						}
					};
					match wait {
						Ok(()) => {}
						Err(e) if !required => {
							tracing::debug!("optional dependency {dep} (required: false) did not satisfy its condition: {e}"
							);
						}
						Err(e) => return Err(e),
					}
				}
			}

			// `up` builds its `pull_policy: build` services in its build pass before
			// this runs, so they are not built a second time here.
			self.acquire_service_image(name, service, file, false)
				.await?;

			let replicas = self.resolve_replicas(name, service);
			// Bound the replica count (covers an untrusted compose `deploy.replicas`/
			// `scale:` as well as `--scale`) before creating any container.
			crate::engine::lifecycle::scale::check_replica_limit(name, replicas)?;
			// A scaled service that publishes a fixed host port cannot start: only
			// one container can bind it. Fail fast with guidance instead of letting
			// replicas 2..N die mid-up with `address already in use`.
			crate::engine::lifecycle::scale::check_scale_port_conflict(name, service, replicas)?;
			// A service pinning an explicit container_name cannot be scaled past one
			// replica without violating its fixed-name contract; reject it rather
			// than inventing `name-1`, `name-2`, … (docker compose refuses this too).
			crate::engine::lifecycle::scale::check_fixed_name_scale(name, service, replicas)?;

			// The environment this service's containers will run with, resolved
			// once and then shared by the hash below and the create payload, so
			// the label a container carries and the environment it is created with
			// describe the same snapshot.
			let env = self.effective_env(service)?;
			let new_hash = config_hash(
				service,
				file,
				&self.project,
				&self.base_dir,
				&self
					.uploaded_file_digests
					.lock()
					.expect("uploaded_file_digests mutex poisoned"),
				&env,
			)?;
			// Shared by this service's replicas only, and created here on purpose:
			// the image acquisition above is over, so nothing this service does
			// moves its tag while the answer is alive.
			let resolved = crate::engine::lifecycle::ResolvedImage::new();

			// Fan the replicas out with the same bounded concurrency the level
			// walk uses, instead of creating and starting them one at a time:
			// `up --scale web=5` used to pay 5x (create+start) in strict
			// sequence. Every replica is still attempted even when one fails
			// (`join_bounded` runs the whole batch), and `first_error` picks the
			// earliest one in replica-index order, so the reported failure stays
			// deterministic regardless of which replica's future happens to
			// finish first.
			let futs = self
				.replica_names_for(name, service, replicas)
				.into_iter()
				.map(|container_name| {
					self.up_one_replica_recorded(
						container_name,
						name,
						service,
						file,
						existing,
						&new_hash,
						&resolved,
						no_recreate,
						force_recreate,
						start,
						&env,
						recorder,
					)
				});
			// Every replica is awaited, even when another replica or a post_start hook
			// fails, and the first error in replica order still wins.
			let mut first_err: Option<ComposeError> = None;
			for result in crate::engine::lifecycle::parallel::join_bounded(futs).await {
				if let Err(e) = result {
					first_err.get_or_insert(e);
				}
			}
			first_err.map_or(Ok(()), Err)
		}
		.await;
		let outcome = recorder
			.lock()
			.unwrap_or_else(|poison| poison.into_inner())
			.clone();
		(outcome, result)
	}

	/// Bring up one replica container of `service`: honor the `no_recreate`/
	/// config-hash skip logic, then fall through to create+start. One future
	/// in the per-service replica fan-out ([`Self::up_one_service`]); safe to
	/// run concurrently with the service's other replicas, since replicas of
	/// one service share no per-replica mutable state: a fixed host port
	/// that would make concurrent starts race is already rejected up front by
	/// `crate::engine::lifecycle::scale::check_scale_port_conflict`.
	// The per-run state is passed as separate values; a struct would only rename the list.
	#[allow(clippy::too_many_arguments)]
	#[cfg(test)]
	pub(crate) async fn up_one_replica(
		&self,
		container_name: String,
		name: &str,
		service: &crate::compose::types::Service,
		file: &ComposeFile,
		existing: &HashMap<String, crate::engine::lifecycle::ExistingContainer>,
		new_hash: &str,
		resolved: &crate::engine::lifecycle::ResolvedImage,
		no_recreate: bool,
		force_recreate: bool,
		start: bool,
		env: &std::collections::BTreeMap<String, String>,
	) -> Result<()> {
		self.up_one_replica_recorded(
			container_name,
			name,
			service,
			file,
			existing,
			new_hash,
			resolved,
			no_recreate,
			force_recreate,
			start,
			env,
			&Mutex::new(ServiceOutcome::default()),
		)
		.await
	}

	/// One replica's work and the replica it completed before it could fail. A
	/// created or replaced container is recorded as soon as it exists, so a
	/// failing `post_start` hook does not hide it.
	// The per-run state is passed as separate values; a struct would only rename the list.
	#[allow(clippy::too_many_arguments)]
	pub(crate) async fn up_one_replica_recorded(
		&self,
		container_name: String,
		name: &str,
		service: &crate::compose::types::Service,
		file: &ComposeFile,
		existing: &HashMap<String, crate::engine::lifecycle::ExistingContainer>,
		new_hash: &str,
		resolved: &crate::engine::lifecycle::ResolvedImage,
		no_recreate: bool,
		force_recreate: bool,
		start: bool,
		env: &std::collections::BTreeMap<String, String>,
		recorder: &Recorder,
	) -> Result<()> {
		let result: Result<()> = async {
			// A name is a replica of this service only when the container carrying it
			// is one. Another service of the project can hold the name of a replica
			// that is missing (`container_name: proj-web-2` on a worker), and a
			// one-off `run` container is not a replica either: leaving it as the
			// replica reports a replica that is not there, and replacing it would
			// delete a container that belongs to something else. A container of a
			// service the file no longer defines is an orphan and keeps being replaced
			// as before: there is no other service to rename.
			if let Some(held) = existing.get(&container_name) {
				let live_owner = held.service.as_deref().filter(|owner| {
					*owner != name
						&& (file.services.contains_key(*owner) || file.jobs.contains_key(*owner))
				});
				let (container, service) = (
					crate::error::sanitize_name(&container_name),
					crate::error::sanitize_name(name),
				);
				if held.oneoff {
					return Err(ComposeError::Unsupported(format!(
						"container name '{container}' is held by a one-off run container, so service \
						 '{service}' cannot use it for a replica; remove that container with \
						 `podman rm` or run it under another --name"
					)));
				}
				if let Some(owner) = live_owner {
					return Err(ComposeError::Unsupported(format!(
						"container name '{container}' is held by service '{}' of this project, so \
						 service '{service}' cannot use it for a replica; change the container_name \
						 of one of the two or keep '{service}' at fewer replicas",
						crate::error::sanitize_name(owner),
					)));
				}
			}
			let present = existing.contains_key(&container_name);
			if !force_recreate {
				// `--no-recreate` keeps the container as it is. For a container that
				// enforces egress, the kept container must carry the configuration the
				// declaration produces, or its routes would be the old ones.
				if no_recreate && present && enforces_egress(service) {
					let current = existing
						.get(&container_name)
						.and_then(|c| c.config_hash.as_deref());
					if current != Some(new_hash) {
						return Err(ComposeError::Unsupported(format!(
						"container '{container_name}' does not carry the current x-podup-egress \
						 configuration of service '{}', and --no-recreate cannot change it; \
						 run up without --no-recreate",
						crate::error::sanitize_name(name)
					)));
					}
				}
				if no_recreate && present {
					tracing::debug!("{container_name} already exists; skipping recreate");
					// `create` leaves an existing container as-is; `up` ensures it runs.
					if start {
						self.ensure_initialized_started(&container_name, name, service, file)
							.await?;
					}
					crate::ui::progress_line(
						"Container",
						&container_name,
						if start { "Running" } else { "Exists" },
					);
					return Ok(());
				}
				// A container keeps its place only in the pod the file asks for: the
				// pod is not part of its config hash, so a change of `x-podman-pod`
				// has to be seen here.
				let member_as_declared = crate::engine::pod::membership_matches(
					file,
					&self.project,
					existing
						.get(&container_name)
						.map_or("", |c| c.pod_name.as_str()),
				)?;
				if member_as_declared
					&& self
						.unchanged(&container_name, name, service, existing, new_hash, resolved)
						.await?
				{
					tracing::debug!("{container_name} is up to date; skipping recreate");
					if start {
						self.ensure_initialized_started(&container_name, name, service, file)
							.await?;
					}
					crate::ui::progress_line(
						"Container",
						&container_name,
						if start { "Running" } else { "Exists" },
					);
					return Ok(());
				}
			}
			// Replacing a container destroys its writable layer, and creating one
			// does not, so the two get different words. Before #1619 both printed
			// `Starting`/`Started`, and the only way to learn that a container had
			// been removed was to compare IDs by hand; `--force-recreate` and
			// `--no-recreate` were unverifiable from the output for the same reason.
			// `Recreating`/`Recreated` is docker compose's word for it too
			// (`Recreate`/`Recreated`, measured on v5.3.1), so a reader of either
			// tool's log reads the same event the same way.
			let (doing, done) = match (present, start) {
				(true, _) => ("Recreating", "Recreated"),
				(false, true) => ("Starting", "Started"),
				(false, false) => ("Creating", "Created"),
			};
			crate::ui::progress::start("Container", &container_name, doing);
			// The removal is recorded as the stop before its DELETE is issued, not when the answer arrives:
			// a sibling's failure can drop this replica while the request is in flight,
			// and the failed run still has to know that a container was removed.
			let issued = Issued {
				removal: &|| record_removal(recorder),
			};
			self.recreate_service_recorded(
				&container_name,
				name,
				service,
				file,
				start,
				env,
				&issued,
			)
			.await?;
			// A replacement that completed is a cause too, whether or not the engine
			// issued its DELETE through the hook (it does not when the container is not
			// its own to remove, and the create then answers as the daemon does).
			if present {
				record_removal(recorder);
			}
			crate::ui::progress_line("Container", &container_name, done);

			// `post_start` hooks run inside a running container, so only on `up`.
			// They write to the terminal, so they run once the row above is
			// closed.
			if start {
				self.run_post_start_hooks(&container_name, service).await?;
			}

			Ok(())
		}
		.await;
		result
	}
}

/// Whether a service's container carries egress enforcement: a declared list,
/// or the generated proxy that serves one.
fn enforces_egress(service: &crate::compose::types::Service) -> bool {
	service.egress.is_some() || service.unknown.contains_key(crate::compose::egress::MARK)
}

/// Records that the removal of an existing container of the service was issued: the
/// service is a cause for its dependents. Recorded before the stop that precedes the DELETE is awaited.
fn record_removal(recorder: &Recorder) {
	recorder
		.lock()
		.unwrap_or_else(|poison| poison.into_inner())
		.replaced = true;
}
