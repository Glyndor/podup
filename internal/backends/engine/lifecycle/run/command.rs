use std::io::Write;

use futures_util::StreamExt;

use crate::compose::types::ComposeFile;
use crate::error::{ComposeError, Result};

use crate::engine::lifecycle::RunOptions;
use crate::engine::write_frame;
use crate::engine::Engine;
use crate::libpod::API_PREFIX;
use crate::ui::progress::{delegate, Stop};

mod signals;

use super::init_service::init_service;
use super::{finish_run, merge_run_environment, overrides};

impl Engine {
	/// Run a one-off command in a new container for a service or a job.
	///
	/// The container is started, its output streamed, and it is removed when done
	/// (unless `opts.rm` is false). A name that is both absent from `services`
	/// and present in `jobs` runs that job, after the services and jobs it
	/// depends on; a job whose `triggers.manual` is `false` is refused.
	///
	/// # Errors
	///
	/// A command that ran and exited non-zero surfaces as
	/// [`ComposeError::RunExited`](crate::ComposeError::RunExited), carrying its
	/// code.
	///
	/// A `--rm` cleanup that failed surfaces as a Podman error when the command
	/// itself succeeded: the removal was asked for, and the container is still
	/// there. When the command failed, its own error is the one reported and the
	/// incomplete cleanup is warned about.
	///
	/// A stream that dies while the container is still running is a failed read,
	/// not a finished command: it returns the transport error and never reaches
	/// the exit-code wait, so there is no code to carry. A stream that ends after
	/// the container has stopped is treated as finished, whether or not its body
	/// was terminated properly, and the exit code is reported as usual.
	///
	/// A SIGINT or SIGTERM received while the run waits for its container is
	/// passed on to the container. The engine answering that the container is not
	/// running, or is gone, is retried until the run ends. Any other refusal is
	/// retried up to a fixed number of tries and then given up, with a warning on
	/// the output, and the run ends with the container's own result. A signal
	/// still not delivered when the container's result is known ends the run with
	/// 130 for SIGINT or 143 for SIGTERM, unless the run itself failed, which keeps
	/// its own error. A signal that arrives during the cleanup is not passed on.
	/// It is not read before the run releases its claim on signals, so it ends the
	/// process with 130 or 143 after the cleanup has been done, in place of the
	/// run's result.
	///
	/// A signal that arrives while the container is being created, and the create
	/// fails, prints the create's error and ends the run with the signal's status,
	/// 130 or 143, not with that error. An error of the session after the container
	/// ran that is not a [`ComposeError::RunExited`] keeps its own error, whatever
	/// signal is waiting; a [`ComposeError::RunExited`] code is replaced by the
	/// signal's status when the signal was not delivered, as above.
	pub async fn run(
		&self,
		file: &ComposeFile,
		service_name: &str,
		opts: RunOptions,
	) -> Result<()> {
		// A name that is not a service but is a job runs the job: the one-off
		// machinery below works on a file in which the job (and the jobs it
		// depends on) sit under `services`.
		let job_view = crate::compose::jobs::job_file_for_run(file, service_name)?;
		let file = job_view.as_ref().unwrap_or(file);
		self.pull_preflight(file)?;
		let RunOptions {
			cmd,
			rm,
			detach,
			env_overrides,
			name_override,
			service_ports,
		} = opts;
		// CLI-only run flags arrive via the engine builder (see `RunOverrides`),
		// keeping the public `RunOptions` API frozen at 1.0.
		let crate::engine::lifecycle::RunOverrides {
			user,
			workdir,
			entrypoint,
			volumes,
			publish,
			interactive,
			no_deps,
		} = self.run_overrides.clone();
		let no_tty = self.run_no_tty;
		// Same rule as `exec`: a TTY on both ends by default, `-T` to opt out,
		// and only when stdin is actually a terminal, so a script or a pipeline
		// keeps the streaming path it has always had, unchanged.
		let want_tty = crate::engine::terminal::wants_interactive_run(no_tty, detach);
		// `-l/--label` is carried on the engine (not `RunOverrides`) to keep the
		// public struct frozen. The `--env-file` list is read where the environment
		// is resolved, not here.
		let labels = self.run_labels.clone();
		let service = file
			.services
			.get(service_name)
			.ok_or_else(|| ComposeError::ServiceNotFound(service_name.into()))?;
		super::egress::refuse_without_proxy(file, service_name, no_deps)?;
		// The one-off's own `tcp:` names, and those of the owner of the proxy it is,
		// are not resolved by the dependencies' `up`. Resolve them here, once, on the
		// file the `up` below and the upload both get.
		let resolved = super::egress::resolved_for_run(file, service_name).await?;
		let file = &resolved;

		if let Some(text) = service.umask.as_deref() {
			crate::compose::types::service::umask::validate_runtime(service_name, text)?;
		}

		// Reject any bad volume/network/container name before creating anything
		// (the run path pre-creates the project networks below).
		self.validate_object_names(file)?;

		// `x-podman-pod`: a run that would replace a stale pod is refused before the
		// dependencies are started, and before anything is pulled or created. Same
		// pre-flight as `up`: `run --no-deps` reaches the pod without it, and would
		// otherwise build the pod from a file whose services disagree on its network
		// mode.
		let pod_ports = if file.podman_pod().map_err(ComposeError::Unsupported)? {
			crate::engine::pod::validate_pod_or_refuse(file).map_err(ComposeError::Unsupported)?;
			let ports: Vec<Vec<crate::ports::ParsedPort>> = file
				.services
				.values()
				.map(|s| crate::ports::parse_ports(&s.ports))
				.collect::<crate::error::Result<Vec<_>>>()?;
			self.refuse_stale_pod(file, &ports).await?;
			Some(ports)
		} else {
			None
		};

		// Compose `run` brings up the service's `depends_on` services first (and
		// waits on their conditions), unless `--no-deps` is given. The service
		// itself is excluded; only its transitive dependencies are started.
		if !no_deps {
			let deps: Vec<String> = crate::engine::lifecycle::targets::expand_targets(
				file,
				&[service_name.to_string()],
				false,
			)
			.map(|set| set.into_iter().filter(|n| n != service_name).collect())
			.unwrap_or_default();
			if !deps.is_empty() {
				self.up_with_options(file, true, &[], &deps, false, false, false, false)
					.await?;
				// `up` waited on the conditions between the dependencies. The
				// ones the target states about its own are waited on here,
				// before its container exists.
				self.wait_target_dependencies(file, service_name).await?;
			}
		}

		// A user-supplied `--name` is taken verbatim (no project prefix), so it can
		// collide with an arbitrary pre-existing container. docker compose errors on
		// such a conflict; podup must NOT force-remove the unrelated container (the
		// idempotent recreate in `create_and_start` would otherwise delete it). The
		// auto-generated default name carries the PID and is unique, so it never
		// needs this guard.
		let user_named = name_override.is_some();
		let run_name = name_override.unwrap_or_else(|| {
			format!("{}-{service_name}-run-{}", self.project, std::process::id())
		});

		let mut run_service = service.clone();
		// `--entrypoint` is split into words and, given with no command, also drops
		// the command the service declared; both follow `docker compose run`.
		overrides::apply_entrypoint_and_command(&mut run_service, entrypoint, cmd)?;
		if let Some(u) = user {
			run_service.user = Some(u);
		}
		if let Some(w) = workdir {
			run_service.working_dir = Some(w);
		}
		// `-i/--interactive` keeps STDIN open on the spec. With a terminal on both
		// ends the container also gets a live stdin attached below; without one
		// this is the same flag it always was.
		if interactive || want_tty {
			run_service.stdin_open = Some(true);
		}
		// Ad-hoc `-v/--volume` mounts append to the service's own mounts in
		// compose short form, parsed downstream like compose file entries.
		for v in volumes {
			run_service
				.volumes
				.push(crate::compose::types::VolumeMount::Short(v));
		}
		// `-l/--label` adds ad-hoc labels to the one-off container, merged over the
		// service's own labels in compose `KEY=VALUE` list form. The one-off marker
		// is not one of them: `create_container` writes it on this container alone.
		{
			let mut list: Vec<String> = run_service
				.labels
				.to_map()
				.into_iter()
				.map(|(k, v)| if v.is_empty() { k } else { format!("{k}={v}") })
				.collect();
			list.extend(labels);
			run_service.labels = crate::compose::types::Labels::List(list);
		}
		// Layer the run container's environment by precedence: the service's own
		// `environment:`, then the `--env-from-file` values, then `-e`, where a later
		// duplicate wins. The `--env-file` list is not a layer of the container: it
		// interpolates the compose file and the `env_file:` entries, and a bare key
		// reads it, so its values reach the container only through those.
		// `--env-from-file` values sit above the service's `environment:` and
		// below `-e`, so they go ahead of the `-e` entries, where a later
		// duplicate wins.
		let env_overrides =
			super::environment::with_env_from_files(&self.run_env_from_files, env_overrides)?;
		if !env_overrides.is_empty() {
			run_service.environment = crate::compose::types::EnvVars::List(merge_run_environment(
				run_service.environment.to_map(),
				env_overrides,
			));
		}
		// A one-off runs once, whatever the service says about restarting.
		overrides::run_once(&mut run_service);
		// Compose `run` does not publish the service's ports unless
		// `--service-ports` is given; otherwise a one-off run would collide
		// with the long-running service's host-port bindings.
		if !service_ports {
			run_service.ports.clear();
		}
		// Explicit `-p/--publish` ports are always bound, even without
		// `--service-ports`, matching `docker compose run -p`.
		for p in publish {
			run_service
				.ports
				.push(crate::compose::types::PortMapping::Short(p));
		}
		// Non-TTY forces Podman's multiplexed log framing, which is what the
		// streaming path below decodes: TTY mode sends raw bytes with no 8-byte
		// header and would garble that reader. The interactive path does not use
		// that reader at all: it attaches to the raw stream, which is exactly the
		// framing a TTY produces. So the two are consistent, not contradictory.
		run_service.tty = want_tty.then_some(true);

		// Seed the board with the rows `run` reports before the container's own
		// output takes over: the project networks, and the image when it still
		// has to be acquired. Asked here rather than derived from the compose
		// file alone, because whether the image is present is the one part of
		// that list the file cannot answer.
		let image_missing = match run_service.image.as_deref() {
			Some(image) => !self.image_present(image).await,
			None => false,
		};
		crate::ui::progress::begin(self.run_resources(file, &run_service, image_missing));
		let prepared = async {
			self.acquire_service_image(service_name, &run_service, file, true)
				.await?;
			// Ensure the project networks exist (compose `run` brings them up like
			// `up` does); the service may reference the synthesized `default`
			// network, which is created here as `{project}_default`.
			self.create_networks(file).await?;
			// The declared volumes are created here for the same reason `up`
			// creates them: the container mounts a volume that carries the
			// project's label and the declared driver options, and an
			// `external: true` volume is checked for existence instead of
			// being left to fail later with an opaque mount error.
			// Only the volumes this container (and its init steps) mounts: another
			// service's volume, possibly an external one that is absent, is not
			// something `run` needs, and must not make it fail.
			let mut mounted: std::collections::HashSet<String> =
				crate::engine::volume_mounts::named_volume_refs(&run_service)
					.into_iter()
					.collect();
			for step in self.pre_start_steps(service_name, &run_service) {
				mounted.extend(crate::engine::volume_mounts::named_volume_refs(&step));
			}
			let mut scoped = file.clone();
			scoped.volumes.retain(|name, _| mounted.contains(name));
			self.create_volumes(&scoped).await?;
			// Inline secrets/configs are created up front (no longer in the
			// per-container build path), so materialise them here too before the run
			// container is created.
			// The generated proxies' rules are already materialised by the
			// dependencies' `up`, with the addresses it resolved; the template
			// without them is not uploaded over them.
			self.create_project_secrets(&super::egress::without_generated_configs(
				file,
				service_name,
			))
			.await?;
			// `x-podman-pod`: the pod exists with the current hash, as checked above,
			// so this creates it or leaves it as it is. A run container joins the same
			// pod as the project's `up` would.
			if let Some(pod_ports) = &pod_ports {
				self.ensure_pod(file, pod_ports).await?;
			}

			// Refuse to clobber a pre-existing container of the same name (data-loss
			// footgun): `create_and_start` would force-remove it. Only the verbatim
			// user-supplied name can collide with something we don't own.
			if user_named && self.container_exists(&run_name).await? {
				return Err(ComposeError::Unsupported(format!(
					"the container name \"{run_name}\" is already in use; remove the existing \
					 container or choose a different --name"
				)));
			}
			Ok(())
		}
		.await;
		// Close the board before the container's own output starts: it is the
		// container that owns the terminal from here on, and a region left open
		// would repaint over its output. `end` is idempotent, so the error path
		// below leaves no hidden cursor either.
		crate::ui::progress::end();
		prepared?;
		// The run holds its signals from here to its cleanup, so none of them
		// ends podup with the container left behind. They are passed on to the
		// container while the run waits for it; one that nothing has read when
		// this claim is dropped ends the process then.
		let mut signals =
			delegate(&[Stop::Interrupt, Stop::Terminate]).map_err(ComposeError::Io)?;

		let pre_start = self
			.run_pre_start(
				&run_name,
				service_name,
				&init_service(service, &run_service),
				file,
			)
			.await;
		// A removal that failed in the step leaves its container to the guard,
		// which finishes it in the background; the error below ends the process,
		// so wait for it first.
		self.client.drain_init_cleanups().await;
		pre_start?;

		// On a start failure (bad --workdir/--user/--entrypoint), the container is
		// created but never starts; with --rm, remove it here so repeated failures
		// don't accumulate orphaned 'Created' containers.
		// Interactive runs create first and start later, with the attach in
		// between: a container started before anything is listening loses
		// whatever it printed in that gap, and for `run`, a one-shot command,
		// that gap is often the entire output.
		// The environment the one-off container runs with, resolved once and
		// handed to the create so the label it carries and the environment it
		// is created with describe the same snapshot.
		let env = self.effective_env(&run_service)?;
		// Every one-off container carries the one-off marker, which keeps
		// `--remove-orphans` from taking it for a service the file no longer defines.
		let created = match self
			.create_container(&run_name, service_name, &run_service, file, &env, true)
			.await
		{
			Ok(created) => created,
			Err(error) => return Err(signals::creation_error(error, &mut signals)),
		};
		// A rejected ownership check or failed create grants no cleanup rights.
		// Never delete by name: another container may have taken it meanwhile.
		let created_id = created
			.get("Id")
			.and_then(serde_json::Value::as_str)
			.filter(|id| !id.is_empty())
			.ok_or_else(|| ComposeError::Unsupported("container creation returned no ID".into()))?;
		// Only `--rm` ever uses this path, and a removed one-off container takes
		// its anonymous volumes with it, as `docker compose run --rm` does.
		let rm_path = crate::engine::lifecycle::container_rm_path(created_id, true, true);
		let start_path = format!(
			"{API_PREFIX}/containers/{}/start",
			crate::libpod::urlencoded(&run_name),
		);
		self.note_ignored_stdin(interactive);
		// `-i` without a terminal: the caller's input goes to the command, so the
		// attach must open before the start. Signals are forwarded while the output
		// is pumped; the `--rm` cleanup runs after that, as on the logs path.
		if interactive && !want_tty && !detach {
			let outcome = match self.attach_and_start(&run_name).await {
				Ok(hijacked) => {
					self.forward_signals(
						&run_name,
						&mut signals,
						self.pump_run(hijacked, &run_name),
					)
					.await
				}
				Err(e) => Err(e),
			};
			let cleanup = if rm {
				self.client.delete_ok(&rm_path).await
			} else {
				Ok(())
			};
			return finish_run(&run_name, outcome, cleanup);
		}
		if !want_tty {
			if let Err(e) = self.client.post_empty_ok(&start_path).await {
				if rm && self.client.delete_ok(&rm_path).await.is_err() {
					tracing::warn!(
						"run: the container could not be removed after the start failed"
					);
				}
				return Err(ComposeError::Podman(e));
			}
		}

		if detach {
			// Echo the started container's name to stdout (gated by progress
			// output), so scripts capturing stdout get an id like
			// `docker compose run -d`.
			crate::ui::result_line(&run_name).map_err(ComposeError::Io)?;
			return Ok(());
		}

		// The interactive path takes over here: it needs the connection kept open
		// in both directions, which the request/response client cannot give it.
		// Same shape `exec` uses.
		if want_tty {
			// In raw mode Ctrl-C reaches the container as a keystroke; this
			// covers a signal sent to podup.
			let session = self.finish_interactive_run(&run_name, rm, &rm_path);
			return self.forward_signals(&run_name, &mut signals, session).await;
		}

		// Stream logs and wait for the exit code. Any failure on this path also
		// triggers the --rm cleanup below, so a failed stream/wait never leaks the
		// running container either. The wait result is captured before cleanup so a
		// failed wait surfaces as an error rather than masked as a successful run.
		let streamed = async {
			let logs_path = format!(
				"{API_PREFIX}/containers/{}/logs?follow=true&stdout=true&stderr=true",
				crate::libpod::urlencoded(&run_name),
			);
			let logs_resp = self
				.client
				.get_stream(&logs_path)
				.await
				.map_err(ComposeError::Podman)?;
			let mut log_stream = crate::libpod::parse_multiplexed(logs_resp.into_body());

			// Lock stdout once for the whole stream instead of re-acquiring the lock
			// (and issuing a syscall) per frame; stdout is ours exclusively on this
			// path. stderr is locked per frame because the tracing subscriber also
			// writes there: holding its lock across the await loop would starve
			// concurrent log emissions. Flush after each frame so `run` streams
			// promptly.
			// Held across the loop but dropped before the recheck below, which
			// awaits: keeping stdout locked across that await would block any
			// concurrent writer for the length of an API round trip.
			let broke = {
				let mut out = std::io::stdout().lock();
				let mut broke = None;
				while let Some(msg) = log_stream.next().await {
					match msg {
						Ok(crate::libpod::LogOutput::StdOut { message }) => {
							if !copy_log_frame(&mut out, &message)? {
								break;
							}
						}
						Ok(crate::libpod::LogOutput::StdErr { message }) => {
							let mut err = std::io::stderr().lock();
							if !copy_log_frame(&mut err, &message)? {
								break;
							}
						}
						// This arm used to abort the run. A lost chunked terminator
						// is indistinguishable at the transport layer from a real
						// mid-stream break (#1104), so aborting here fails a run
						// whose command actually succeeded, on any version that
						// drops it. Deciding out of band instead: the container's
						// own state answers what the transport cannot.
						Err(e) => {
							broke = Some(e);
							break;
						}
					}
				}
				broke
			};
			if let Some(e) = broke {
				// Still running means the output really was truncated and the
				// stream failed. Stopped means the command finished and only the
				// terminator went missing, so fall through to `wait`, which
				// reports the exit code the run actually produced.
				if crate::engine::query::stream_broke_mid_output(
					self.still_running_after_break(&run_name).await,
				) {
					return Err(ComposeError::Podman(e));
				}
				tracing::debug!("run {run_name}: log stream ended as the container stopped: {e}");
			}

			let wait_path = format!(
				"{API_PREFIX}/containers/{}/wait?condition=stopped",
				crate::libpod::urlencoded(&run_name),
			);
			self.client
				.post_empty_json_unbounded::<i64>(&wait_path)
				.await
				.map_err(ComposeError::Podman)
		};
		let outcome: Result<i64> = self
			.forward_signals(&run_name, &mut signals, streamed)
			.await;

		let cleanup = if rm {
			self.client.delete_ok(&rm_path).await
		} else {
			Ok(())
		};

		finish_run(&run_name, outcome, cleanup)
	}
}

/// Write one frame of a `run` log stream and flush it.
///
/// `Ok(false)` means the reader of the pipe has closed it, so the rest of the
/// output has nowhere to go and the caller stops copying. The run still waits
/// for its container and removes it, which is why this does not exit the
/// process the way `settle` does for the printers. A full disk or any other
/// failure is an error: the output the caller asked for cannot be delivered.
fn copy_log_frame<W: Write>(out: &mut W, bytes: &[u8]) -> Result<bool> {
	match write_frame(out, bytes).and_then(|()| out.flush()) {
		Ok(()) => Ok(true),
		Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => Ok(false),
		Err(e) => Err(ComposeError::Io(e)),
	}
}

/// What a non-interactive `run` does when its log stream dies under it.
///
/// The stream arm used to abort the run on any error. A lost chunked terminator
/// is indistinguishable at the transport layer from a real break (#1104), so
/// that failed a `run` whose command had succeeded. The container's state is the
/// out-of-band answer, and `wait` then reports the real exit code.
#[cfg(test)]
#[cfg(unix)]
mod stream_end_tests;

/// A stale pod refuses `run` before the service's dependencies are created.
#[cfg(test)]
#[cfg(unix)]
mod stale_pod_tests;

/// The write of one log frame, and what a closed reader and a full disk mean.
#[cfg(test)]
mod copy_frame_tests;

/// The board `run` opens over the networks and image it reports before the
/// container's own output takes over (#1671).
#[cfg(all(test, unix))]
mod board_tests;

/// The volumes a one-off `run` creates and checks before its container.
#[cfg(all(test, unix))]
mod volumes_tests;

/// The signals of a one-off `run` reach its container.
#[cfg(all(test, unix))]
mod signal_tests;

/// The `--env-file` list of a one-off `run` is not a source of its environment.
#[cfg(all(test, unix))]
mod env_file_tests;

/// `run` with the name of a job.
#[cfg(all(test, unix))]
mod job_tests;

/// `run` rebuilds a service whose `pull_policy` is `build`.
#[cfg(all(test, unix))]
mod pull_policy_build_tests;

/// A detached one-off `run` of a service carries the one-off marker.
#[cfg(all(test, unix))]
mod oneoff_label_tests;
