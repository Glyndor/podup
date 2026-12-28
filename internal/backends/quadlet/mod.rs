//! Translate a parsed compose file into Podman Quadlet unit files.
//!
//! Quadlet is Podman's systemd integration: declarative `.container`,
//! `.network` and `.volume` units placed under
//! `~/.config/containers/systemd/` that a systemd generator turns into
//! services, so systemd owns the lifecycle (boot, restart, dependencies)
//! instead of a long-running `podup` process.
//!
//! This is an additive export path, not a replacement for the runner. It
//! maps the common compose fields and warns, loudly and never silently, for
//! every field that is set but has no Quadlet equivalent yet, so generated
//! units never quietly drop configuration.

mod exported_names;
mod jobs;
mod ownership;
/// Entry point for the fuzz harness, compiled only under `test-helpers`.
#[cfg(feature = "test-helpers")]
pub(crate) use jobs::fuzz_hook;
pub use jobs::stale_timers;
pub(crate) use ownership::{drop_in, pod_drop_in, DROP_IN_NAME};
#[cfg(test)]
mod floor;
#[cfg(test)]
pub(crate) use floor::min_podman;
mod publishing;
pub use publishing::write_units;
pub(crate) use publishing::{check_unit_owners, write_autostart_units};
mod render;
/// The writer's own escaping of a unit value, so code that rewrites a
/// rendered unit writes the value the way the writer would have written it.
pub(crate) use render::escape_unit_value;
mod secrets_unit;
mod unit;
mod unit_file;
mod warnings;

use std::cell::Cell;

use crate::compose::types::ComposeFile;
use crate::error::{ComposeError, Result};
use crate::ports::parse_ports;
pub(crate) use unit::is_rootless_user_mode;
use unit::{
	build_unit, container_unit_with_mode, environment_file, network_unit, volume_unit,
	zero_replica_build_warning, ContainerUnitMode, PodFields, UnitContext,
};

/// The end of the name of the file that carries a service's `environment:`
/// values next to its container unit.
pub(crate) const ENV_FILE_SUFFIX: &str = ".podup.env";

/// The unit files a scheduled job of `project` writes under its name: its
/// container, its build and its env file. The autostart install does not write
/// them, and the timer of an exported job starts the container, so a reinstall
/// keeps the ones the export of the file writes.
pub(crate) fn job_unit_files(project: &str, job: &str) -> Vec<String> {
	let stem = render::unit_stem(project, job);
	vec![
		format!("{stem}.container"),
		format!("{stem}.build"),
		format!("{stem}{ENV_FILE_SUFFIX}"),
	]
}

/// Validate compose data before writing Quadlet units.
pub fn validate_for_quadlet(file: &ComposeFile) -> Result<()> {
	refuse_unexportable(file)?;
	// A pod is refused here as `up` refuses it: the `.pod` unit is written from
	// this file, and a shape the pod cannot run on would otherwise be written as a
	// bridge pod beside containers that need pasta.
	if file.podman_pod().map_err(ComposeError::Unsupported)? {
		crate::engine::validate_pod_or_refuse(file).map_err(ComposeError::Unsupported)?;
	}
	// The services of the file itself, without the jobs that the view below adds:
	// a namespace is shared with a service's container only.
	let plain_services = &file.services;
	// A job is written by the same code as a service, so it must pass the same
	// checks: its `command`, ports and limits reach a unit file.
	let with_jobs;
	let file = if file.jobs.is_empty() {
		file
	} else {
		with_jobs = crate::compose::jobs::with_jobs_as_services(file);
		&with_jobs
	};
	crate::engine::build::validate_pull_fields(file)?;
	exported_names::validate_exported_names(file)?;
	if let Err(e @ ComposeError::CircularDependency(_)) = crate::compose::resolve_order(file) {
		return Err(e);
	}
	for (name, svc) in &file.services {
		for (field, mode) in [("ipc", &svc.ipc), ("pid", &svc.pid)] {
			if let Some(target) = mode.as_deref().and_then(|m| m.strip_prefix("service:")) {
				if !file.services.contains_key(target) {
					return Err(ComposeError::Unsupported(format!(
						"service '{}': {field} references missing service '{}'",
						crate::error::sanitize_name(name),
						crate::error::sanitize_name(target)
					)));
				}
				// The view above also holds the jobs, whose containers a unit cannot
				// share a namespace with, so a job is refused here.
				if !plain_services.contains_key(target) {
					return Err(ComposeError::Unsupported(format!(
						"service '{}': {field} references job '{}'; a namespace is shared only with a service",
						crate::error::sanitize_name(name),
						crate::error::sanitize_name(target)
					)));
				}
			}
		}
		// Podman only allows a custom hostname in a private UTS namespace.
		// Quadlet's generator accepts the pair and would defer failure to boot.
		if svc.hostname.is_some() && svc.uts.as_deref().is_some_and(|m| m != "private") {
			return Err(ComposeError::Unsupported(format!(
				"service '{}': hostname requires a private uts namespace; remove hostname or set uts: private",
				crate::error::sanitize_name(name)
			)));
		}
		if let Some(text) = svc.umask.as_deref() {
			crate::compose::types::service::umask::validate_runtime(name, text)?;
		}
		if svc.image.is_none() && svc.build.is_none() {
			return Err(ComposeError::NoImageOrBuild(name.clone()));
		}
		// `Secret=` is a comma-separated list of `key=value` options, so a comma, an
		// equals sign or a control character in a name, a target or an owner would
		// move the split. The unit writer drops them, which silently turns a target
		// `a,b` into `ab` and mounts the secret somewhere `up` does not, so the
		// export refuses it and says which field.
		for secret in &svc.secrets {
			use crate::compose::types::ServiceSecretRef;
			let fields: Vec<(&str, Option<&str>)> = match secret {
				ServiceSecretRef::Short(name) => vec![("source", Some(name.as_str()))],
				ServiceSecretRef::Long {
					source,
					target,
					uid,
					gid,
					..
				} => vec![
					("source", Some(source.as_str())),
					("target", target.as_deref()),
					("uid", uid.as_deref()),
					("gid", gid.as_deref()),
				],
			};
			for (field, value) in fields {
				if value.is_some_and(|v| v.chars().any(|c| c == ',' || c == '=' || c.is_control()))
				{
					return Err(ComposeError::Unsupported(format!(
						"service '{}': a secret {field} with a comma, an equals sign or a control \
						 character cannot be written in a Quadlet unit; rename it",
						crate::error::sanitize_name(name)
					)));
				}
			}
		}
		// Quadlet reads an `Image=` that ends in `.build` or `.image` as a
		// reference to a unit of that name, and refuses the whole unit when there
		// is none ("requested Quadlet image ... was not found"). `up` pulls such a
		// name like any other, so the export refuses it instead of writing a unit
		// that cannot start.
		if svc.build.is_none() {
			if let Some(image) = svc.image.as_deref() {
				if image.ends_with(".build") || image.ends_with(".image") {
					return Err(ComposeError::Unsupported(format!(
						"service '{}': image '{}' ends in .build or .image, which Quadlet reads as a \
						 reference to a unit instead of a registry name; give the image a registry \
						 or a tag so it no longer ends that way",
						crate::error::sanitize_name(name),
						crate::error::sanitize_name(image)
					)));
				}
			}
		}
		parse_ports(&svc.ports)?;
		// Quadlet writes a mount as `Volume=source:target[:options]`, so a colon
		// inside a long-form path moves the split and Podman mounts something else.
		for vol in &svc.volumes {
			if let crate::compose::types::VolumeMount::Long { source, target, .. } = vol {
				if source.as_deref().is_some_and(|p| p.contains(':')) || target.contains(':') {
					return Err(ComposeError::Unsupported(format!(
						"service '{}': a colon in a mount path cannot be written in a Quadlet unit",
						crate::error::sanitize_name(name)
					)));
				}
			}
		}
		// The same refusal as `up`: Podman has no `uid=`/`gid=` for a tmpfs, and a
		// unit that carried one would fail when it starts.
		for entry in svc.tmpfs.to_list() {
			crate::libpod::validate::translate_entry(&entry, svc.user.as_deref()).map_err(
				|why| {
					ComposeError::Unsupported(format!(
						"service '{}': tmpfs '{}': {why}",
						crate::error::sanitize_name(name),
						crate::error::sanitize_name(&entry)
					))
				},
			)?;
		}
		for (field, cmd) in [("command", &svc.command), ("entrypoint", &svc.entrypoint)] {
			if cmd.as_ref().is_some_and(render::has_lone_semicolon_word) {
				return Err(ComposeError::Unsupported(format!(
					"service '{name}': a lone `;` argument or an unterminated quote in {field} cannot be written in a Quadlet unit"
				)));
			}
		}
		if let Some(mem) = svc.mem_limit.as_ref().filter(|m| !m.trim().is_empty()) {
			if crate::size::parse_memory(mem).is_none() {
				return Err(ComposeError::Unsupported(format!(
					"service '{name}': mem_limit '{mem}' is not a valid memory size"
				)));
			}
		}
		// Reject a typo'd `pull_policy:` up front rather than letting it
		// become a `Pull=alaways` line Quadlet would either silently drop or
		// fail at daemon-reload. The prebuilt-mode autostart path overrides
		// the service's pull policy to `never` and never emits the user's
		// value, so without this check a typo'd `pull_policy: alaways`
		// installs cleanly as `Pull=never` even though the user clearly
		// asked for something specific. `generate quadlet` does emit the
		// user's value verbatim, so an invalid one would also write a
		// broken `Pull=` line: same root cause, same fix.
	}
	Ok(())
}

/// Refuse, on the whole file, the declarations the Quadlet export cannot write:
/// `x-podup-egress` and `x-podup-ingress`, with the proxy and the filter they
/// generate. A command that filters services by profile calls it before the
/// filter: the filter could drop the service that declares, and leave podup's
/// networks behind with nothing that explains them. `validate_for_quadlet`
/// calls it too, so both refusals stay in one place.
pub fn refuse_unexportable(file: &ComposeFile) -> Result<()> {
	refuse_egress(file)?;
	refuse_ingress(file)
}

/// [`validate_for_quadlet`] for the command that writes the units: it also checks
/// the configs and secrets the secrets unit creates, and refuses, before anything
/// is written, a `file:` secret or config that `up` would refuse and that the unit
/// could not create (a link, a directory, a pipe, a mode with an execute bit, a
/// name Podman cannot carry, two sources). It reads the files, so it needs the
/// project and the directory that relative paths are resolved against.
pub fn validate_for_quadlet_in(
	file: &ComposeFile,
	project: &str,
	base_dir: &std::path::Path,
) -> Result<()> {
	validate_for_quadlet(file)?;
	let with_jobs;
	let checked = if file.jobs.is_empty() {
		file
	} else {
		with_jobs = crate::compose::jobs::with_jobs_as_services(file);
		&with_jobs
	};
	secrets_unit::validate(checked)?;
	secrets_unit::refusals(file, project, base_dir)
}

thread_local! {
	/// CLI `--no-warn` flag honoured by the Quadlet path's advisory warnings
	/// (a network alias that is not exported, a network mode a pod ignores).
	/// Set by `write_quadlet` when the CLI parsed `--no-warn` and consulted
	/// before each of those `tracing::warn!`. The security warnings (host
	/// network, `container:` network, privileged) are not gated on it.
	///
	/// The live engine path carries the flag on `Engine::no_warn`; the Quadlet
	/// path goes through a free function and has no such struct, so a
	/// thread-local is the smallest non-breaking plumbing. The Quadlet command
	/// runs synchronously on the CLI thread, so a thread-local has the same
	/// observable behaviour as a parameter would.
	static NO_WARN: Cell<bool> = const { Cell::new(false) };
}

/// Set the Quadlet-path `--no-warn` flag for the current thread; restores the
/// previous value on drop. The CLI driver wraps its call to `write_quadlet`
/// in this scope so `container_unit_with_mode` can read it via
/// `is_no_warn_set`.
pub struct NoWarnGuard {
	prev: bool,
}

impl Default for NoWarnGuard {
	fn default() -> Self {
		Self::new()
	}
}

impl NoWarnGuard {
	/// Activate `--no-warn` for the current thread until the guard is dropped.
	/// Invoked by the CLI driver around `write_quadlet`; embedders that drive
	/// the Quadlet path directly can use the same guard for the same effect.
	pub fn new() -> Self {
		let prev = NO_WARN.with(|c| c.get());
		NO_WARN.with(|c| c.set(true));
		Self { prev }
	}
}

impl Drop for NoWarnGuard {
	fn drop(&mut self) {
		NO_WARN.with(|c| c.set(self.prev));
	}
}

/// Whether `--no-warn` is active on the current thread. Read by
/// the Quadlet path before each advisory `tracing::warn!`.
pub(crate) fn is_no_warn_set() -> bool {
	NO_WARN.with(|c| c.get())
}

/// A single generated file, a unit or the env file a container unit reads: its
/// name and full contents.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct QuadletUnit {
	/// File name, e.g. `web.container` or `db-data.volume`.
	pub filename: String,
	/// Full file contents, ending in a newline.
	pub contents: String,
}

/// The result of a generation run: the units plus any warnings about set but
/// unmapped fields.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct QuadletOutput {
	/// Generated unit files, in a deterministic order.
	pub units: Vec<QuadletUnit>,
	/// Human-readable warnings for compose fields with no Quadlet mapping.
	pub warnings: Vec<String>,
}

impl QuadletOutput {
	/// The first unit file whose name, or whose systemd service, another unit
	/// already has, if any. Distinct compose keys can sanitize to the same stem
	/// (e.g. `web:1` and `web_1` both become `web_1`); writing them would silently
	/// overwrite one unit, dropping a service/network/volume from the export. And
	/// files with different names can make one service: `web.build` and
	/// `web-build.container` are both `web-build.service`, so one would silently
	/// shadow the other. Callers surface either as an error.
	pub fn duplicate_filename(&self) -> Option<&str> {
		let mut files = std::collections::HashSet::new();
		let mut services = std::collections::HashSet::new();
		self.units
			.iter()
			.find(|u| {
				let repeated_file = !files.insert(u.filename.as_str());
				let repeated_service =
					service_of(&u.filename).is_some_and(|name| !services.insert(name));
				repeated_file || repeated_service
			})
			.map(|u| u.filename.as_str())
	}
}

/// The systemd service a unit file becomes, with Quadlet's naming (measured on
/// Podman 6.2.1); `None` for a file that is not a service of its own, a timer.
fn service_of(filename: &str) -> Option<String> {
	let (stem, kind) = filename.rsplit_once('.')?;
	match kind {
		"container" | "kube" | "service" => Some(format!("{stem}.service")),
		"build" | "image" | "network" | "pod" | "volume" => Some(format!("{stem}-{kind}.service")),
		_ => None,
	}
}

/// Translate a compose file into Quadlet units for the given project name,
/// resolving relative build contexts against the current directory (the common
/// case: running from the project directory). Use [`generate_at`] to resolve them
/// against an explicit base directory instead.
pub fn generate(file: &ComposeFile, project: &str) -> QuadletOutput {
	generate_at(file, project, &std::env::current_dir().unwrap_or_default())
}

/// As [`generate`], but resolves a service's relative `build:` context against
/// `base_dir` (the compose file's directory) rather than the current directory.
/// The systemd generator runs a `.build` unit with no cwd, so a unit written for
/// it must carry an absolute `SetWorkingDirectory`; pass the compose base here.
///
/// Emits one `.container` per service, one `.network` per declared network,
/// and one `.volume` per declared named volume. A service with `environment:`
/// values also gets a `.podup.env` file, which holds them. Replica scaling, inline-Dockerfile
/// builds, and other fields without a Quadlet mapping are reported as warnings
/// rather than silently dropped.
pub fn generate_at(file: &ComposeFile, project: &str, base_dir: &std::path::Path) -> QuadletOutput {
	generate_with_mode(file, project, base_dir, ContainerUnitMode::Standard)
}

/// As [`generate_at`], but renders `.container` units in the
/// `ContainerUnitMode::Prebuilt` shape quadlet-mode autostart needs. Used
/// only by [`crate::autostart::install_quadlet`]: the standard
/// `podup generate quadlet` output keeps its `Image=<stem>.build` form, so a
/// plain `generate -o <dir>` is still valid for users who wire their own
/// dependency between boot and the build service. In prebuilt mode, a
/// buildable container unit gets `Image=<tag>` and `Pull=never` so Quadlet adds
/// no `Requires=`/`After=` on the sibling build service, and the `.build`
/// unit is still written so `podup autostart rebuild` can restart it on
/// demand. Services without a buildable `build:` render identically under
/// both modes.
pub fn generate_for_autostart(
	file: &ComposeFile,
	project: &str,
	base_dir: &std::path::Path,
) -> QuadletOutput {
	generate_with_mode(file, project, base_dir, ContainerUnitMode::Prebuilt)
}

/// Shared body behind [`generate_at`] and [`generate_for_autostart`]. Both
/// shapes agree on networks, volumes, pod units and `.build` units; they
/// differ in the container mode.
fn generate_with_mode(
	file: &ComposeFile,
	project: &str,
	base_dir: &std::path::Path,
	mode: ContainerUnitMode,
) -> QuadletOutput {
	let mut out = QuadletOutput::default();

	// External networks/volumes are assumed to pre-exist. Emitting a unit would
	// make systemd try to (re-)create them, so skip them here; the container unit
	// references such resources by their existing name instead.
	for (name, cfg) in &file.networks {
		if cfg.as_ref().is_some_and(|c| c.external == Some(true)) {
			continue;
		}
		out.units.push(network_unit(name, project, cfg.as_ref()));
		// `podman network create` (and therefore Quadlet) exposes no key for IPAM
		// options beyond the IPAM driver, so `ipam.options` cannot be emitted. The
		// live engine forwards them via the libpod API directly, so warn rather than
		// let `generate` silently diverge from `up`.
		if let Some(c) = cfg {
			if let Some(ipam) = &c.ipam {
				if !ipam.options.is_empty() {
					out.warnings.push(format!(
						"network '{name}': ipam.options have no Quadlet key and are not emitted; \
						 the live engine forwards them but `generate` cannot"
					));
				}
			}
		}
	}
	for (name, cfg) in &file.volumes {
		if cfg.as_ref().is_some_and(|c| c.external == Some(true)) {
			continue;
		}
		out.units.push(volume_unit(name, project, cfg.as_ref()));
		// Podman's generator drops a `Driver=image` unit that has no `Image=`,
		// and the containers that mount the volume then fail to start.
		if let Some(c) = cfg {
			if c.driver.as_deref() == Some("image") && !c.driver_opts.contains_key("image") {
				out.warnings.push(format!(
					"volume '{name}': driver image needs driver_opts.image; without it Quadlet \
					 drops the volume unit"
				));
			}
		}
	}

	let declared_volumes: Vec<&str> = file
		.volumes
		.iter()
		.filter(|(_, cfg)| cfg.as_ref().is_none_or(|c| c.external != Some(true)))
		.map(|(name, _)| name.as_str())
		.collect();
	let pod_fields = PodFields::new(file);

	// `x-podman-pod: true` opts the project into one-pod-per-project
	// semantics: emit one `.pod` unit that carries the union of every
	// service's ports/networks/host entries, and let the `.container`
	// units reference it via `Pod=<stem>.pod`. No-op when the extension
	// is not set.
	if file.podman_pod().unwrap_or(false) {
		out.warnings.extend(pod_fields.warnings());
	}
	let installed = mode == ContainerUnitMode::Prebuilt;
	if let Some(pod) = crate::quadlet::unit::pod_unit(project, file, &pod_fields, installed) {
		out.units.push(pod);
	}
	let declared_networks: Vec<&str> = file
		.networks
		.iter()
		.filter(|(_, cfg)| cfg.as_ref().is_none_or(|c| c.external != Some(true)))
		.map(|(name, _)| name.as_str())
		.collect();
	// The names the external networks and volumes really have on the host.
	// A compose `name:` overrides the key, and the unit has to name the
	// resource by that name: the key is only how the compose file refers
	// to it.
	let external_networks: render::ExternalNames<'_> = file
		.networks
		.iter()
		.filter_map(|(key, cfg)| {
			let cfg = cfg.as_ref()?;
			(cfg.external == Some(true))
				.then_some((key.as_str(), cfg.name.as_deref().unwrap_or(key.as_str())))
		})
		.collect();
	let external_volumes: render::ExternalNames<'_> = file
		.volumes
		.iter()
		.filter_map(|(key, cfg)| {
			let cfg = cfg.as_ref()?;
			(cfg.external == Some(true))
				.then_some((key.as_str(), cfg.name.as_deref().unwrap_or(key.as_str())))
		})
		.collect();
	// The services and jobs whose `links:` give another service a network alias.
	let linkers: Vec<&crate::compose::types::Service> = file
		.services
		.values()
		.chain(file.jobs.values().map(|job| &job.service))
		.collect();
	let ctx = UnitContext {
		project,
		declared_volumes: &declared_volumes,
		declared_networks: &declared_networks,
		external_networks: &external_networks,
		external_volumes: &external_volumes,
		secrets: &file.secrets,
		configs: &file.configs,
		secrets_unit: mode == ContainerUnitMode::Standard,
		file,
		base_dir,
		services: &file.services,
		linkers: &linkers,
		// `x-podman-pod: true` opts each container into the project pod,
		// dropping the per-container `PublishPort=` / `Network=` lines that
		// the pod now owns. A typo in the extension (anything other than a
		// YAML bool) is treated as "not enabled" rather than failing the
		// whole generate; the live engine rejects it earlier, so a
		// generate that already passed validation never lands here.
		pod_mode: file.podman_pod().unwrap_or(false),
		// Pass the agreed pod-level network mode (when there is one) so
		// each `.container` unit can decide whether its own `network_mode`
		// is the one the pod carries (silent) or something else (warn).
		// Computed the same way the live engine does, so the Quadlet path
		// and `up` agree on what the pod is on.
		pod_network_mode: crate::engine::pod_network_mode(file),
		pod_fields: &pod_fields,
	};
	for (name, service) in &file.services {
		// A service scaled to zero runs no container, so it gets no unit, no env
		// file and no build; the warning says so rather than leaving it silent.
		if crate::engine::declared_replicas(service) == 0 {
			out.warnings.push(format!(
				"{name}: scale/replicas is 0; no unit is written for this service and it is not started"
			));
			out.warnings.extend(zero_replica_build_warning(
				name,
				project,
				service,
				&file.services,
			));
			continue;
		}
		// Emit a `.build` unit first so the systemd generator builds the image
		// before the container that references it via `Image=<stem>.build`.
		if let Some(unit) = build_unit(
			name,
			project,
			service,
			base_dir,
			&file.secrets,
			&mut out.warnings,
		) {
			out.units.push(unit);
		}
		// Before the container unit that names it.
		out.units.extend(environment_file(project, name, service));
		out.units.push(container_unit_with_mode(
			name,
			service,
			&ctx,
			&mut out.warnings,
			mode,
		));
	}

	// Jobs go after the services, and only in the standard shape: `autostart`
	// enables the units it installs, and nothing may enable a timer on a
	// project's behalf there.
	match mode {
		ContainerUnitMode::Standard => {
			jobs::append_job_units(file, &ctx, &mut out);
		}
		ContainerUnitMode::Prebuilt => {
			out.warnings.extend(warnings::jobs_not_exported(&file.jobs));
		}
	}

	// The secrets and configs the containers mount, created before they start.
	let (secrets_unit, secret_warnings) =
		secrets_unit::build(file, project, base_dir, mode == ContainerUnitMode::Standard);
	out.warnings.extend(secret_warnings);
	if let Some(unit) = secrets_unit {
		let taken = out
			.units
			.iter()
			.filter_map(|u| u.filename.strip_suffix(".container"))
			.any(|stem| format!("{stem}.service") == unit.filename);
		if taken {
			out.warnings.push(format!(
				"the secrets unit {} was not written: a service of that name has the same unit; \
				 rename the service",
				unit.filename
			));
		} else {
			out.units.push(unit);
		}
	}

	out
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "environment_file_tests.rs"]
mod environment_file_tests;

#[cfg(test)]
#[path = "ownership_tests.rs"]
mod ownership_tests;

#[cfg(test)]
#[path = "exported_names_tests.rs"]
mod exported_names_tests;

#[cfg(test)]
#[path = "no_warn_tests.rs"]
mod no_warn_tests;

#[cfg(all(test, unix))]
#[path = "unit_file_tests.rs"]
mod unit_file_tests;

/// A service that enforces egress cannot be exported: its generated proxy
/// mounts its rules as inline content, which no unit writes. Checked here, in
/// the one validator the export, the autostart install and `generate` all pass.
fn refuse_egress(file: &ComposeFile) -> Result<()> {
	for (name, svc) in file
		.services
		.iter()
		.chain(file.jobs.iter().map(|(n, j)| (n, &j.service)))
	{
		if svc.egress.is_some() || svc.unknown.contains_key(crate::compose::egress::MARK) {
			return Err(ComposeError::Unsupported(format!(
				"service '{}' declares x-podup-egress or is its egress proxy, and its rules are inline \
				 content that the Quadlet export does not write yet; export with podup up, or remove \
				 x-podup-egress",
				crate::error::sanitize_name(name)
			)));
		}
		// An init step is refused like the container it belongs to, and named
		// by its own place in the file.
		for (step_name, step) in crate::compose::pre_start::declared_steps(name, svc) {
			if step.egress.is_some() {
				return Err(ComposeError::Unsupported(format!(
					"'{}' declares x-podup-egress, and its rules are inline content that the Quadlet \
					 export does not write yet; export with podup up, or remove x-podup-egress",
					crate::error::sanitize_name(&step_name)
				)));
			}
		}
	}
	Ok(())
}

/// A service that asks for an ingress filter cannot be exported: its generated
/// filter mounts its policy as inline content, which no unit writes. Checked
/// here, in the one validator the export, the autostart install and
/// `generate` all pass.
fn refuse_ingress(file: &ComposeFile) -> Result<()> {
	for (name, svc) in file
		.services
		.iter()
		.chain(file.jobs.iter().map(|(n, j)| (n, &j.service)))
	{
		if svc.ingress.is_some() {
			return Err(ComposeError::Unsupported(format!(
				"service '{}' declares x-podup-ingress, and the policy of its filter is inline \
				 content that the Quadlet export does not write yet; run the project with podup \
				 up, or remove x-podup-ingress",
				crate::error::sanitize_name(name)
			)));
		}
		if svc.unknown.contains_key(crate::compose::ingress::MARK) {
			return Err(ComposeError::Unsupported(format!(
				"service '{}' is a generated ingress filter, and its policy is inline content \
				 that the Quadlet export does not write yet; run the project with podup up, or \
				 remove x-podup-ingress from the service it stands in front of",
				crate::error::sanitize_name(name)
			)));
		}
		// An init step is read the same way as the container it belongs to, so a
		// step that declares the filter is refused here too, and named.
		for (step_name, step) in crate::compose::pre_start::declared_steps(name, svc) {
			if step.ingress.is_some() {
				return Err(ComposeError::Unsupported(format!(
					"'{}' declares x-podup-ingress, and the policy of its filter is inline content \
					 that the Quadlet export does not write yet; run the project with podup up, or \
					 remove x-podup-ingress",
					crate::error::sanitize_name(&step_name)
				)));
			}
		}
	}
	Ok(())
}
