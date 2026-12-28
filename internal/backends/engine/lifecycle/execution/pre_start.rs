//! Ordered ephemeral containers, separate from hooks executed in the service.

use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::backends::engine::workload::readiness::sidecar::Origin;
use crate::compose::pre_start::build_steps;
use crate::compose::types::{ComposeFile, Service};
use crate::engine::container::Issued;
use crate::engine::Engine;
use crate::error::{ComposeError, Result};
use crate::libpod::{urlencoded, API_PREFIX};

static NEXT_INIT: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy)]
enum Action {
	Run,
	Remove,
}

/// Keep cleanup in the same sequence on start, wait and process failures.
async fn execute_steps<F, Fut>(steps: &[Service], mut perform: F) -> Result<()>
where
	F: FnMut(usize, Action) -> Fut,
	Fut: Future<Output = Result<i64>>,
{
	for index in 0..steps.len() {
		let outcome = perform(index, Action::Run).await;
		let cleanup = perform(index, Action::Remove).await;
		let result = outcome
			.and_then(|code| {
				if code == 0 {
					Ok(())
				} else {
					Err(ComposeError::PreStart(format!("exited with code {code}")))
				}
			})
			.and(cleanup.map(|_| ()));
		result.map_err(|e| ComposeError::PreStart(format!("pre_start step {}: {e}", index + 1)))?;
	}
	Ok(())
}

impl Engine {
	/// Resolve inherited images once, using the same tag as the owning service.
	pub(in crate::backends::engine::lifecycle) fn pre_start_steps(
		&self,
		service_name: &str,
		service: &Service,
	) -> Vec<Service> {
		let mut steps = build_steps(service);
		for (step, declared) in steps.iter_mut().zip(&service.pre_start) {
			if declared.image.is_none() && declared.build.is_none() {
				step.image = Some(self.service_image_tag(service_name, service));
				step.build = None;
			}
		}
		steps
	}

	/// Reuse a running service without repeating its completed initialization.
	pub(in crate::backends::engine) async fn ensure_initialized_started(
		&self,
		container_name: &str,
		name: &str,
		service: &Service,
		file: &ComposeFile,
	) -> Result<()> {
		// Read before anything here starts the container: a container already
		// running is accepted at once by the sidecar check, not waited for.
		let origin = if self.container_still_running(container_name).await == Some(true) {
			Origin::AlreadyRunning
		} else {
			Origin::StartedNow
		};
		if !service.pre_start.is_empty()
			&& self.container_still_running(container_name).await != Some(true)
		{
			self.run_pre_start(container_name, name, service, file)
				.await?;
		}
		self.ensure_started(container_name).await?;
		self.settle_sidecar(container_name, service, origin).await
	}

	/// Recreate the service container the way `up` does: the `pre_start`
	/// steps run before the container exists, and the container is then
	/// created (and started).
	///
	/// `up` and `watch` recreate the same container, and sharing the
	/// sequence is what keeps a watch rebuild from starting a container
	/// without the initialization `up` gives it.
	///
	/// The `post_start` hooks are not part of this: they write their output
	/// to the terminal, so the caller closes its progress row before
	/// running them (see `Engine::run_post_start_hooks`).
	pub(in crate::backends::engine) async fn recreate_service(
		&self,
		container_name: &str,
		service_name: &str,
		service: &Service,
		file: &ComposeFile,
		start: bool,
		env: &std::collections::BTreeMap<String, String>,
	) -> Result<()> {
		self.recreate_service_recorded(
			container_name,
			service_name,
			service,
			file,
			start,
			env,
			&Issued { removal: &|| {} },
		)
		.await
	}

	/// As [`Self::recreate_service`], reporting each request as it is issued (see
	/// [`Issued`]).
	// The per-run state is passed as separate values; a struct would only rename the list.
	#[allow(clippy::too_many_arguments)]
	pub(in crate::backends::engine) async fn recreate_service_recorded(
		&self,
		container_name: &str,
		service_name: &str,
		service: &Service,
		file: &ComposeFile,
		start: bool,
		env: &std::collections::BTreeMap<String, String>,
		issued: &Issued<'_>,
	) -> Result<()> {
		self.run_pre_start(container_name, service_name, service, file)
			.await?;
		// A `pre_start` step may write the very `env_file` the service reads, so
		// the environment captured before it ran can be stale. Read it again once
		// the steps are done; the label and the payload then describe one snapshot.
		let refreshed;
		let env = if service.pre_start.is_empty() {
			env
		} else {
			refreshed = self.effective_env(service)?;
			&refreshed
		};
		self.create_and_start_recorded(
			container_name,
			service_name,
			service,
			file,
			start,
			env,
			issued,
		)
		.await
	}

	/// Finish init work before a caller may create or start the service container.
	pub(in crate::backends::engine) async fn run_pre_start(
		&self,
		container_name: &str,
		service_name: &str,
		service: &Service,
		file: &ComposeFile,
	) -> Result<()> {
		let steps = self.pre_start_steps(service_name, service);
		for (i, step) in steps.iter().enumerate() {
			crate::libpod::validate::pre_validate_spec(
				&format!("{service_name} pre_start step {}", i + 1),
				step,
			)?;
		}
		let serial = NEXT_INIT.fetch_add(1, Ordering::Relaxed);
		let names: Vec<String> = (1..=steps.len())
			.map(|i| {
				format!(
					"{container_name}-pre-start-{}-{serial}-{i}",
					std::process::id()
				)
			})
			.collect();
		let cleanup: Vec<_> = names.iter().map(|_| std::sync::Mutex::new(None)).collect();
		let result = execute_steps(&steps, |index, action| {
			let step = &steps[index];
			let name = &names[index];
			let step_name = format!("{service_name}-pre-start-{}", index + 1);
			let guard = &cleanup[index];
			async move {
				let path = format!("{API_PREFIX}/containers/{}", urlencoded(name));
				match action {
					Action::Run => {
						// The owning service already acquired its image before init work.
						let declared = &service.pre_start[index];
						if declared.image.is_some() || declared.build.is_some() {
							// `up`'s build pass covers only the services, so an init step
							// keeps the presence check and is not rebuilt for its policy.
							self.acquire_service_image(&step_name, step, file, false)
								.await?;
						}
						*guard.lock().unwrap() = Some(
							self.client
								.init_cleanup(format!("{path}?force=true&volumes=true")),
						);
						let env = self.effective_env(step)?;
						self.create_and_start(name, &step_name, step, file, true, &env)
							.await?;
						self.client
							.post_empty_json_unbounded::<i64>(&format!(
								"{path}/wait?condition=stopped"
							))
							.await
							.map_err(ComposeError::Podman)
					}
					Action::Remove => {
						match self
							.client
							.delete_ok(&format!("{path}?force=true&volumes=true"))
							.await
						{
							Ok(()) => {
								if let Some(mut g) = guard.lock().unwrap().take() {
									g.disarm();
								}
								Ok(0)
							}
							Err(e) if e.is_status(404) => {
								if let Some(mut g) = guard.lock().unwrap().take() {
									g.disarm();
								}
								Ok(0)
							}
							Err(e) => Err(ComposeError::Podman(e)),
						}
					}
				}
			}
		})
		.await;
		result.map_err(|e| ComposeError::PreStart(format!("service '{service_name}': {e}")))
	}
}

#[cfg(test)]
#[path = "pre_start_tests.rs"]
mod pre_start_tests;
