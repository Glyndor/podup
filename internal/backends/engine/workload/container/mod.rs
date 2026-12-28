//! Container creation and start: assembles a libpod `SpecGenerator` from a
//! [`Service`] and starts the container.

use std::collections::HashMap;

use crate::backends::engine::objects::ownership::Owner;
use crate::compose::types::{ComposeFile, Service};
use crate::error::{ComposeError, Result};
use crate::libpod::types::container::{LinuxResources, Namespace};
use crate::libpod::urlencoded;
use crate::libpod::validate::pre_validate_spec;
use crate::libpod::API_PREFIX;
use crate::size;

mod anon_volumes;
mod fields;
pub(in crate::backends::engine) mod host;
mod id_range;
mod image_healthcheck;
mod inputs;
mod oneoff;
mod resolve;
mod security;
mod slow_socket;
mod spec;
mod warnings;

pub(crate) use resolve::{config_hash, effective_env, resolve_bind_source};
use resolve::{explain_create_error, translate_bind_sources};
use resolve::{resolve_stop_signal, resolve_volumes_from};
pub(crate) use spec::{build_spec_generator, NamespaceInputs, SecurityInputs, SpecInputs};
use warnings::host_mode;
use warnings::rootless;

pub(crate) use fields::device_spec_parts;
pub(crate) use fields::{
	read_label_file_labels, resolve_container_labels, LabelFileIssue, LabelFileLabels,
};
pub(crate) use host_mode::check_host_mode;
pub(crate) use security::parse_device_cgroup_rule;

use crate::backends::engine::workload::readiness::sidecar::Origin;
use crate::engine::container_config::{
	build_healthcheck, build_healthcheck_inheriting, build_log_config, build_resource_limits,
	build_restart_policy, build_ulimits,
};
use crate::engine::network::{resolve_network_mode, resolve_service_namespace};
use crate::engine::volume_mounts::{build_mounts_all, ensure_required_bind_sources};
use crate::engine::Engine;
use fields::{build_blkio_config, warn_swarm_only_deploy};
// Re-exported at the container root so `crate::engine::container::*` is a
// valid path inside the crate (lib.rs's `effective_no_new_privileges`
// wrapper reaches it for the audit module, #1743). Private here would shadow
// the `pub(crate)` visibility into private.
pub(crate) use security::parse_bool_value;
pub(crate) use security::parse_security_opts;

/// What a recorded create reports as it issues its requests: the removal of the
/// existing container, before its stop and DELETE are awaited.
pub(in crate::backends::engine) struct Issued<'a> {
	/// Runs when the removal of the existing container is issued.
	pub(in crate::backends::engine) removal: &'a (dyn Fn() + Sync),
}

impl Engine {
	pub(in crate::backends::engine) async fn create_and_start(
		&self,
		container_name: &str,
		service_name: &str,
		service: &Service,
		file: &ComposeFile,
		start: bool,
		env: &std::collections::BTreeMap<String, String>,
	) -> Result<()> {
		self.create_and_start_recorded(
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

	/// As [`Self::create_and_start`], reporting each request as it is issued (see
	/// [`Issued`]).
	// The per-run state is passed as separate values; a struct would only rename the list.
	#[allow(clippy::too_many_arguments)]
	pub(in crate::backends::engine) async fn create_and_start_recorded(
		&self,
		container_name: &str,
		service_name: &str,
		service: &Service,
		file: &ComposeFile,
		start: bool,
		env: &std::collections::BTreeMap<String, String>,
		issued: &Issued<'_>,
	) -> Result<()> {
		// A replica or an init step, never a one-off.
		let created = self
			.create_container_recorded(
				container_name,
				service_name,
				service,
				file,
				env,
				issued,
				false,
			)
			.await;
		let mut start_attempted = false;
		let result = match created {
			Ok(_) if start => {
				start_attempted = true;
				match self.start_surviving_timeout(container_name).await {
					Err(e) => Err(ComposeError::Podman(e)),
					// A generated sidecar is checked after its start; nothing else is.
					Ok(()) => {
						self.settle_sidecar(container_name, service, Origin::StartedNow)
							.await
					}
				}
			}
			Ok(_) => Ok(()),
			Err(e) => Err(e),
		};
		// Once the start has been attempted, the ports of this container are bound
		// or they are not, so the claims made for it are no longer needed. A
		// container that was created and never started binds nothing yet, so its
		// claims stay: another create of this run must not take the same port.
		if start_attempted || result.is_err() {
			host::published_ports::release_claims(&self.host_port_claims, container_name);
		}
		result
	}

	/// Create a container without starting it, retaining the daemon's response
	/// so a one-off run can clean up its own creation by ID after a failed start.
	/// `oneoff` is true for the container a `run` makes and false for a replica.
	pub(in crate::backends::engine) async fn create_container(
		&self,
		container_name: &str,
		service_name: &str,
		service: &Service,
		file: &ComposeFile,
		env: &std::collections::BTreeMap<String, String>,
		oneoff: bool,
	) -> Result<serde_json::Value> {
		let created = self
			.create_container_recorded(
				container_name,
				service_name,
				service,
				file,
				env,
				&Issued { removal: &|| {} },
				oneoff,
			)
			.await;
		// The caller starts a created container later, so its claims stay until
		// the engine is dropped. A failed create binds nothing: its claims go now.
		if created.is_err() {
			host::published_ports::release_claims(&self.host_port_claims, container_name);
		}
		created
	}

	/// As [`Self::create_container`], reporting each request as it is issued (see
	/// [`Issued`]).
	// The per-run state is passed as separate values; a struct would only rename the list.
	#[allow(clippy::too_many_arguments)]
	pub(in crate::backends::engine) async fn create_container_recorded(
		&self,
		container_name: &str,
		service_name: &str,
		service: &Service,
		file: &ComposeFile,
		env: &std::collections::BTreeMap<String, String>,
		issued: &Issued<'_>,
		oneoff: bool,
	) -> Result<serde_json::Value> {
		// Reject an invalid container name client-side (podman would otherwise
		// answer with an opaque HTTP 500 from its name-regex check). Covers the
		// ad-hoc `run --name` path too, which never passes through the up-time
		// preflight in `validate_object_names`.
		crate::engine::project::names::ensure_valid_object_name(
			"container",
			service_name,
			container_name,
		)?;

		let derived_image;
		let image: &str = if let Some(img) = service.image.as_deref() {
			img
		} else if service.build.is_some() {
			// No `image:`, so reference the exact tag the build step produced for this
			// build-only service (project-scoped `{project}-{service}:latest`). Must
			// stay in lockstep with `primary_build_tag`, or `up --build` creates the
			// container against a name no built image carries (HTTP 404: no such image).
			derived_image =
				crate::engine::build::primary_build_tag(&self.project, service_name, None);
			&derived_image
		} else {
			return Err(ComposeError::NoImageOrBuild(service_name.into()));
		};

		warn_swarm_only_deploy(service_name, service);

		// --- Environment ---
		// The environment the container runs with, resolved by the caller: the
		// same map the config hash is built from, so the label this container
		// carries and the environment it is created with describe one snapshot.
		let spec_env: HashMap<String, String> =
			env.iter().map(|(k, v)| (k.clone(), v.clone())).collect();

		// Every secret/config source (inline, `file:` and `external: true`) is
		// injected as a Podman-native secret, never a bind mount. The ones podup
		// owns are created up front by `create_project_secrets`; here we only build
		// the references and preflight external ones for existence.
		let native_secrets = self.build_native_secrets(service, file).await?;
		ensure_required_bind_sources(service_name, service, &self.base_dir)?;
		let (mut mounts, mut named_volumes) = build_mounts_all(service, &self.base_dir);
		// Relative bind sources resolve against the project base directory and, on
		// Windows, translate to the path inside the Podman machine.
		translate_bind_sources(&mut mounts, service_name, &self.base_dir)?;
		let machine_sources: Vec<String> = mounts.iter().filter_map(|m| m.source.clone()).collect();
		// Map each named-volume reference to the actual volume name created by
		// create_volumes (project-prefixed, custom `name:`, or external).
		for nv in &mut named_volumes {
			nv.name = self.resolved_volume_name(&nv.name, file)?;
		}
		// A replacement is created under the staging name and takes the name once the
		// container it replaces is gone (see `retire_replaced`), so a create that fails
		// leaves that container running as it was. A container of this project under
		// the staging name is one an earlier run left behind: it is removed before a
		// replacement is created, and after the create when the name is free.
		let owner = self
			.object_owner("containers", container_name, &["/Config/Labels"])
			.await?;
		self.require_owned("container", container_name, &owner)?;
		let replacing = owner != Owner::Absent;
		let staging = staging_name(container_name);
		// Read without refusing a foreign container: one that holds the staging name
		// makes the create below fail, and nothing is removed for it.
		let leftover = matches!(
			self.object_owner("containers", &staging, &["/Config/Labels"])
				.await?,
			Owner::Project(ref p) if *p == self.project
		);
		let create_name = if replacing {
			staging.as_str()
		} else {
			container_name
		};
		if replacing && leftover {
			self.remove_leftover(&staging).await?;
		}
		// The container this one replaces may carry anonymous volumes: one
		// per compose `volumes:` entry declared without a source, and one per
		// `VOLUME` directive of the image. The replacement inherits them by
		// destination, so the data they hold survives the recreate instead
		// of staying behind in a volume nothing points at. `-V/--renew-anon-
		// volumes` is the way to ask for fresh ones instead. When no container
		// holds the name but a staged one of this project does, an earlier
		// replacement was cut short after its predecessor was removed, and the
		// volumes are on the staged container.
		if !self.renew_anon_volumes {
			let predecessor = if leftover && !replacing {
				staging.as_str()
			} else {
				container_name
			};
			self.inherit_anonymous_volumes(
				container_name,
				predecessor,
				image,
				&mut named_volumes,
				&mounts,
			)
			.await?;
		}

		// --- Port mappings ---
		// In pod mode the pod publishes every service's ports: a container
		// inside a pod cannot publish ports of its own, so the per-container
		// list is empty. The pod already aggregated the union via
		// `Engine::ensure_pod`; sending ports here would conflict.
		let in_pod = file
			.podman_pod()
			.map_err(crate::error::ComposeError::Unsupported)?;
		// The host ports the services of this project name: a range of one
		// service never takes one of them, whatever order the services are
		// created in.
		let named: std::collections::HashSet<(String, u16)> = file
			.services
			.values()
			.flat_map(|svc| crate::ports::parse_ports(&svc.ports).unwrap_or_default())
			.filter(|p| p.host_range.is_none())
			.filter_map(|p| p.host_port.map(|port| (p.protocol.clone(), port)))
			.collect();
		let (portmappings, expose) = self
			.compute_portmappings_and_expose(container_name, service, in_pod, &named)
			.await?;

		// --- Restart policy ---
		let (restart_policy, restart_tries) = build_restart_policy(service);

		// --- Logging ---
		let mut log_configuration = build_log_config(service_name, service.logging.as_ref())?;
		self.drop_tag_for_host_default(service_name, log_configuration.as_mut())
			.await;

		// --- Networks ---
		// In pod mode the container joins the pod's shared namespace, so its
		// own `networks:` map and `netns` are empty. Pod mode rejects any
		// service carrying `network_mode:` up front (see
		// `validate_pod_or_refuse`), so the only branch here is "no
		// per-container networks".
		let (netns, mut networks) = if in_pod {
			(None, HashMap::new())
		} else {
			resolve_network_mode(service_name, service, file, &self.project)
		};
		oneoff::drop_service_aliases(oneoff, &mut networks);

		// --- Labels ---
		let labels = self.compute_container_labels(service, file, service_name, env, oneoff)?;
		// The hash this create sends. A container found under the same name is
		// adopted only when it carries this hash (see `slow_socket`).
		let config_hash = labels.get("podup.config-hash").cloned();

		// annotations
		let annotations: HashMap<String, String> = service.annotations.to_map();

		// --- Sysctls ---
		let sysctl: HashMap<String, String> = service.sysctls.to_map();

		// --- Resource limits ---
		let mut resource_limits = build_resource_limits(service);
		if let Some(blkio) = build_blkio_config(service) {
			resource_limits
				.get_or_insert_with(LinuxResources::default)
				.block_io = Some(blkio);
		}
		// A limit the host's cgroup layout cannot honour makes the OCI
		// runtime refuse the container, so it is dropped before the spec
		// goes out and the operator is told which one went.
		self.drop_unsupported_limits(service_name, &mut resource_limits)
			.await;

		// --- Ulimits ---
		let ulimits = build_ulimits(service);

		// --- Devices ---
		let (devices, device_cgroup_rule) = self.compute_devices_and_rules(service);

		// --- Security options (decomposed onto SpecGenerator fields) ---
		let security = parse_security_opts(service);

		// Pre-validate the `SpecGenerator` fields libpod validates on its own
		// (namespace modes, `device_cgroup_rule` access strings), so a rejected
		// value surfaces as a `PodmanError::Field` carrying the compose-side
		// field name and offending value instead of libpod's raw validator
		// text. The up-front `run_up` call has already rejected any invalid
		// value before a single resource was created (#1867); this per-service
		// call is a belt to that loop's braces, kept here so a future field
		// added to the validator that only `create_and_start` sees still
		// surfaces as the same field-shaped error.
		pre_validate_spec(service_name, service)?;

		// --- Namespace modes, platform, links, volumes_from ---
		let pidns = service
			.pid
			.as_deref()
			.map(|m| Namespace::parse(resolve_service_namespace(m, file, &self.project)));
		let ipcns = service
			.ipc
			.as_deref()
			.map(|m| Namespace::parse(resolve_service_namespace(m, file, &self.project)));
		let utsns = service.uts.as_deref().map(Namespace::parse);
		let cgroupns = service.cgroup.as_deref().map(Namespace::parse);
		// In pod mode the user namespace is the pod's; a member must not set
		// its own (Podman's CLI refuses the pair, and the API would give the
		// member a namespace the pod does not share).
		let userns = if in_pod {
			None
		} else {
			service.userns_mode.as_deref().map(Namespace::parse)
		};
		// Read before `userns` moves into the spec. Both `keep-id` and
		// `keep-id:<opts>` parse to the `keep-id` mode; a pod member has no
		// user namespace of its own and never takes the lock.
		let keep_id_create = userns.as_ref().is_some_and(|ns| ns.mode() == "keep-id");
		let (image_os, image_arch) = service
			.platform
			.as_deref()
			.map(crate::backends::engine::images::platform::Platform::parse)
			.map_or((None, None), |p| (p.os, p.arch));
		let volumes_from = resolve_volumes_from(service, file, &self.project);
		let stop_timeout = service
			.stop_grace_period
			.as_deref()
			.and_then(size::parse_duration_secs_rounded_up);

		if service.mac_address.is_some() {
			tracing::warn!(
				"service \"{service_name}\": top-level mac_address is deprecated; \
				move it to networks.<network>.mac_address"
			);
		}

		// A caveat is advice about what rootless Podman cannot do, not a risk the
		// file creates, so `--no-warn` silences it.
		if !self.no_warn {
			for warning in rootless::rootless_caveat_warnings(service_name, service) {
				tracing::warn!("{warning}");
			}
		}

		// Surface every active host-binding / privilege-escalation mode the
		// compose file declared. The warning is emitted *before* the spec is
		// POSTed so a host-mode the operator did not intend never reaches the
		// daemon: the log line is the only signal they get, and it has to
		// arrive before the API call succeeds. These are security warnings, so
		// `--no-warn` does not silence them: a file that was written
		// deliberately still says, on every run, what it opens up.
		for w in check_host_mode(service_name, service) {
			tracing::warn!("{}", w.message);
		}

		let stop_signal = service
			.stop_signal
			.as_deref()
			.map(resolve_stop_signal)
			.transpose()?;

		// Only a healthcheck that sends something can leave a value out for the
		// image to fill, so only then is the image asked.
		let image_healthcheck = match service.healthcheck.as_ref() {
			Some(hc) if !hc.is_disabled() && build_healthcheck(hc).is_some() => {
				self.image_healthcheck(image).await
			}
			_ => None,
		};
		let spec = build_spec_generator(
			&self.project,
			service,
			service
				.healthcheck
				.as_ref()
				.and_then(|hc| build_healthcheck_inheriting(hc, image_healthcheck.as_ref())),
			log_configuration,
			match service
				.healthcheck
				.as_ref()
				.map(crate::compose::types::HealthCheck::podman_on_failure)
				.transpose()
			{
				Ok(action) => action.flatten().map(|a| match a {
					crate::compose::types::HealthOnFailure::None => {
						crate::libpod::types::container::HealthCheckOnFailureAction::None
					}
					crate::compose::types::HealthOnFailure::Kill => {
						crate::libpod::types::container::HealthCheckOnFailureAction::Kill
					}
					crate::compose::types::HealthOnFailure::Restart => {
						crate::libpod::types::container::HealthCheckOnFailureAction::Restart
					}
					crate::compose::types::HealthOnFailure::Stop => {
						crate::libpod::types::container::HealthCheckOnFailureAction::Stop
					}
				}),
				Err(e) => {
					return Err(crate::error::ComposeError::Unsupported(format!(
						"{service_name}: {e}"
					)))
				}
			},
			SpecInputs {
				in_pod,
				container_name: create_name.to_string(),
				image: image.to_string(),
				portmappings,
				expose,
				networks,
				netns,
				labels,
				annotations,
				sysctl,
				resource_limits,
				ulimits,
				mounts,
				named_volumes,
				volumes_from,
				native_secrets,
				devices,
				device_cgroup_rule,
				security: SecurityInputs {
					selinux_opts: security.selinux_opts,
					apparmor_profile: security.apparmor_profile,
					seccomp_profile_path: security.seccomp_profile_path,
					no_new_privileges: security.no_new_privileges,
					mask: security.mask,
					unmask: security.unmask,
				},
				namespaces: NamespaceInputs {
					userns,
					pidns,
					ipcns,
					utsns,
					cgroupns,
				},
				restart: (restart_policy, restart_tries),
				stop_signal_timeout: (stop_signal, stop_timeout),
				command: service.command.as_ref().map(|c| c.to_container_override()),
				entrypoint: service
					.entrypoint
					.as_ref()
					.map(|c| c.to_container_override()),
				env: spec_env,
				image_platform: (image_os, image_arch),
				storage_opts: service.storage_opt.clone(),
			},
		)?;

		// Only the create is serialised (`Engine::keep_id_create`); the guard
		// drops before the start, so starts stay concurrent.
		let keep_id_guard = if keep_id_create {
			Some(self.keep_id_create.lock().await)
		} else {
			None
		};
		let created = self
			.create_with_id_range(
				service_name,
				service,
				create_name,
				&spec,
				config_hash.as_deref(),
				image,
			)
			.await
			.map_err(|e| {
				explain_create_error(e, &machine_sources, crate::host_path::PathStyle::host())
			})?;
		drop(keep_id_guard);
		self.settle_pod_handover(container_name);
		if replacing {
			self.retire_replaced(container_name, &staging, service, issued)
				.await?;
		} else if leftover {
			self.remove_leftover(&staging).await?;
		}

		Ok(created)
	}

	/// Remove a container of this project that an earlier run left under the
	/// staging name. Anonymous volumes stay, since the replacement may mount them,
	/// unless `-V/--renew-anon-volumes` asked for fresh ones. A container that is
	/// already gone is not an error.
	async fn remove_leftover(&self, staging: &str) -> Result<()> {
		let path =
			crate::engine::lifecycle::container_rm_path(staging, self.renew_anon_volumes, true);
		match self.client.delete_ok(&path).await {
			Ok(()) => Ok(()),
			Err(e) if e.is_status(404) => Ok(()),
			Err(e) => Err(ComposeError::Podman(e)),
		}
	}

	/// Give the replacement the name of the container it replaces. The old container
	/// is stopped with the grace period `up` was asked for, then removed, and the
	/// staged replacement is renamed to take its name. Anonymous volumes stay with
	/// the old container unless `-V/--renew-anon-volumes` asked for fresh ones. A
	/// removal the daemon refuses starts the old container again and is returned,
	/// and the name is not handed over. A failure before the rename leaves the
	/// replacement under the staging name, and the next run finishes the job.
	async fn retire_replaced(
		&self,
		container_name: &str,
		staging: &str,
		service: &Service,
		issued: &Issued<'_>,
	) -> Result<()> {
		// Recorded before the stop is awaited: a cancelled stop still leaves the
		// removal behind. If the removal fails, the dependents restart once more
		// than needed, which is safe.
		(issued.removal)();
		let grace = self.grace_period_secs(service);
		let stop_path = format!(
			"{API_PREFIX}/containers/{}/stop?timeout={}",
			urlencoded(container_name),
			crate::engine::lifecycle::stop_timeout_param(grace),
		);
		// A stop that fails or runs past its deadline is not fatal: the forced removal
		// below ends the container regardless.
		if let Err(e) = self
			.client
			.post_empty_ok_within(&stop_path, crate::engine::lifecycle::stop_deadline(grace))
			.await
		{
			if !e.is_status(404) {
				tracing::warn!("could not stop {container_name}: {e}");
			}
		}
		let rm_path = crate::engine::lifecycle::container_rm_path(
			container_name,
			self.renew_anon_volumes,
			true,
		);
		if let Err(e) = self.client.delete_ok(&rm_path).await {
			// The old container is still there, stopped: it is started again, so the
			// service keeps running as it was, and the refused removal is the error.
			let start_path = format!(
				"{API_PREFIX}/containers/{}/start",
				urlencoded(container_name)
			);
			if let Err(start) = self.client.post_empty_ok(&start_path).await {
				if !start.is_status(404) {
					tracing::warn!("could not start {container_name} again: {start}");
				}
			}
			return Err(ComposeError::Podman(e));
		}
		let rename_path = format!(
			"{API_PREFIX}/containers/{}/rename?name={}",
			urlencoded(staging),
			urlencoded(container_name),
		);
		match self.client.post_empty_ok(&rename_path).await {
			Ok(()) => Ok(()),
			Err(e) if e.is_status(404) => {
				// The staged replacement is gone, which another run causes when it removes
				// the staged container of this project. The name is read again, so the
				// error says what holds it now.
				let held = match self
					.object_owner("containers", container_name, &["/Config/Labels"])
					.await?
				{
					Owner::Absent => "free",
					Owner::Project(p) if p == self.project => "held by this project",
					Owner::Project(_) => "held by another project",
					Owner::Unlabelled => "held by a container podup did not create",
				};
				Err(ComposeError::Unsupported(format!(
					"{container_name} was replaced by another run while this one renamed its \
					 replacement; the name is {held}; run up again"
				)))
			}
			Err(e) => Err(ComposeError::Podman(e)),
		}
	}
}

/// The name a replacement of `container_name` is created under until the
/// container it replaces is gone.
fn staging_name(container_name: &str) -> String {
	format!("{container_name}-podup-new")
}

#[cfg(test)]
#[path = "mod_tests.rs"]
mod tests;

// The fake Podman speaks over a Unix socket, so this test does not build
// on Windows, like every other test that starts it.
#[cfg(all(test, unix))]
mod spec_body_tests;

#[cfg(all(test, unix))]
#[path = "replacement_staging_tests.rs"]
mod replacement_staging_tests;

#[cfg(all(test, unix))]
#[path = "replacement_retire_tests.rs"]
mod replacement_retire_tests;

#[cfg(all(test, unix))]
#[path = "anon_volumes_tests.rs"]
mod anon_volumes_tests;

#[cfg(all(test, unix))]
#[path = "no_warn_tests.rs"]
mod no_warn_tests;
