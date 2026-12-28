//! The `autostart` command group: manage a rootless `systemctl --user` unit that
//! brings the compose stack up at boot. Split out of `main::run` so that function
//! stays within the source line limit; `install` and `status` work from the
//! compose file alone and never contact Podman, while `uninstall --purge` is the
//! only branch that connects (to run the `down -v` teardown).

use std::path::PathBuf;

use podup::compose::types::ComposeFile;
use podup::ComposeError;

use crate::cli::{AutostartCommands, AutostartMode};

/// The slice of CLI globals the `autostart` dispatch needs, gathered up so the
/// already-consumed `Cli` (its `project` is moved earlier) need not be borrowed
/// whole.
pub(crate) struct AutostartEnv<'a> {
	pub profile: &'a [String],
	pub env_files: &'a [String],
	pub socket: Option<String>,
	/// Connection-pool cap forwarded to [`Client::with_pool_size`]. `None`
	/// means use [`Client::DEFAULT_POOL_SIZE`].
	pub connection_pool_size: Option<usize>,
	/// The project directory the operator selected, if any.
	///
	/// It is the base directory for relative paths, so the unit has to carry
	/// it: podup resolves those paths against the compose file's own
	/// directory otherwise, and the boot path would resolve them somewhere
	/// else than the operator's own run did.
	pub project_directory: Option<PathBuf>,
	/// `--dry-run`: print the unit and the actions, change nothing.
	pub dry_run: bool,
}

/// Handle the `autostart` command group. `install` and `status` never contact
/// Podman; `uninstall --purge` is the only branch that connects, to run the
/// `down -v` teardown.
pub(crate) async fn dispatch(
	env: &AutostartEnv<'_>,
	compose_files: &[PathBuf],
	project: String,
	base_dir: PathBuf,
	file: &ComposeFile,
	kind: &AutostartCommands,
) -> podup::Result<()> {
	// Install needs systemd: refuse a host without it before anything else, Podman
	// included, is looked at. A dry-run install only judges the operating system.
	// Rebuild, uninstall and status are judged by their own code: a dry run of them
	// prints the plan and changes nothing, so it never refuses on a missing systemctl
	// on Linux.
	if let AutostartCommands::Install { .. } = kind {
		podup::autostart::require_systemd(&podup::autostart::RealSystemCtl, env.dry_run)?;
	}
	match kind {
		AutostartCommands::Install {
			mode: AutostartMode::Quadlet,
			no_start,
			auto_update,
		} => {
			if let Some(interval) = auto_update {
				return Err(ComposeError::Autostart(format!(
					"--auto-update is only valid with --mode service (got {}); quadlet mode already \
					 drives auto-update through podman-auto-update.timer",
					interval.as_str()
				)));
			}
			// Quadlet mode hands the stack to systemd as native units rendered from
			// the compose file. It still needs the base directory absolute: a
			// `.build` unit's context is resolved by the systemd generator with no
			// cwd, so a relative context would look under the unit directory.
			let base_dir = podup::shown_path(&base_dir);
			// Only the services the active profiles select are part of the
			// project: a unit for a service behind an inactive profile would
			// start a container the operator's own run never starts.
			let selected = quadlet_selected(file, env.profile)?;
			podup::autostart::install_quadlet(
				&podup::autostart::RealSystemCtl,
				&selected,
				&project,
				&base_dir,
				*no_start,
				env.dry_run,
			)
		}
		AutostartCommands::Install {
			mode: AutostartMode::Service,
			no_start,
			auto_update,
		} => {
			let unit = service_unit_opts(env, compose_files, &project, &base_dir, file)?;
			let opts = podup::autostart::InstallOptions::new(unit)
				.with_no_start(*no_start)
				.with_dry_run(env.dry_run)
				.with_auto_update_interval(auto_update.map(|i| i.as_str().to_string()));
			podup::autostart::install(&podup::autostart::RealSystemCtl, &opts)
		}
		AutostartCommands::Install {
			mode: AutostartMode::Start,
			no_start,
			auto_update,
		} => {
			if let Some(interval) = auto_update {
				return Err(ComposeError::Autostart(format!(
					"--auto-update is only valid with --mode service (got {}); start mode has no \
					 compose front-end on the boot path to run",
					interval.as_str()
				)));
			}
			// Start mode's whole point is that the boot path holds no compose
			// file, so the container name has to be resolved here, once, and
			// baked into the unit. `sole_container` is also the refusal: it is
			// what rejects a multi-service or scaled project and names the mode
			// to use instead. Only the services the active profiles select
			// count: a service behind an inactive profile is not part of the
			// project, and it must not make the mode refuse a project that
			// has one active service.
			let selected = selected_services(file, env.profile);
			let container = podup::autostart::sole_container(&selected, &project)
				.map_err(|why| ComposeError::Autostart(why.to_string()))?;
			// systemd resolves an exec line with no PATH of its own, so the unit
			// needs podman by absolute path rather than by name.
			let podman = resolve_podman()?;
			let opts = start_unit_opts(env, &project, &container, podman, &selected);

			// The one check that needs a live Podman. Start mode restores what
			// the store holds and deliberately does not reconcile, so a
			// container that is absent, or present but no longer matching the
			// file, must be refused HERE, at install, where a human is
			// watching. At boot there is no podup to notice: that is the cost of
			// keeping it off the boot path, not an oversight.
			//
			// Skipped under --dry-run, which exists to show the unit without
			// touching anything, including the socket.
			if !env.dry_run {
				let client = podup::podman::connect_checked(
					env.socket.as_deref(),
					env.connection_pool_size
						.unwrap_or(podup::Client::DEFAULT_POOL_SIZE),
				)
				.await?;
				let engine =
					podup::Engine::with_base_dir(client, project.clone(), base_dir.clone());
				precheck_start_mode(&engine, &selected, &opts.container).await?;
			}

			podup::autostart::install_start(
				&podup::autostart::RealSystemCtl,
				&opts,
				env.dry_run,
				*no_start,
			)
		}
		AutostartCommands::Uninstall { purge } if env.dry_run => {
			// The dry run prints the same plan the real uninstall would follow. It
			// reads the unit folder and probes systemd, and never connects to Podman:
			// the `--purge` teardown is named here but not run.
			let lines = match podup::autostart::installed_mode(&project)? {
				podup::autostart::InstalledMode::Quadlet => {
					podup::autostart::plan_uninstall_quadlet(
						&podup::autostart::RealSystemCtl,
						&project,
					)?
				}
				_ => podup::autostart::plan_uninstall(&podup::autostart::RealSystemCtl, &project)?,
			};
			for line in &lines {
				podup::ui::outln!("{line}")?;
			}
			if *purge {
				podup::ui::outln!("# would run: podman down -v for {project}")?;
			}
			Ok(())
		}
		AutostartCommands::Uninstall { purge } => {
			// Remove whichever mode is installed; the two never coexist, and asking
			// the user to name the mode only risks a no-op against the wrong one.
			// Hold the uninstall's outcome rather than `?`-ing it here. By the time
			// it can fail, some unit files may be gone, so short-circuiting would
			// skip `--purge` exactly when the stack is still up and most needs
			// tearing down, leaving its named volumes behind and the state
			// unrecognisable. Purge first, report the failure after.
			let uninstalled = match podup::autostart::installed_mode(&project)? {
				podup::autostart::InstalledMode::Quadlet => {
					podup::autostart::uninstall_quadlet(&podup::autostart::RealSystemCtl, &project)
				}
				// Service or nothing installed: the service uninstall is idempotent and
				// prints "already removed" when there is nothing there.
				_ => podup::autostart::uninstall(&podup::autostart::RealSystemCtl, &project),
			};
			if *purge {
				// `--purge` is the only autostart branch that touches Podman: tear the
				// stack down and remove its named volumes via the normal `down -v` path.
				let client = podup::podman::connect_checked(
					env.socket.as_deref(),
					env.connection_pool_size
						.unwrap_or(podup::Client::DEFAULT_POOL_SIZE),
				)
				.await?
				.with_dry_run(env.dry_run);
				let engine = podup::Engine::with_base_dir(client, project, base_dir);
				let _lock = engine.lock_project()?;
				engine.down_with_options(file, true).await?;
			}
			uninstalled
		}
		AutostartCommands::Status => {
			podup::autostart::status(&podup::autostart::RealSystemCtl, &project)
		}
		AutostartCommands::Rebuild { service } if env.dry_run => {
			let lines = podup::autostart::plan_rebuild_quadlet(
				&podup::autostart::RealSystemCtl,
				&project,
				service.as_deref(),
			)?;
			for line in &lines {
				podup::ui::outln!("{line}")?;
			}
			Ok(())
		}
		AutostartCommands::Rebuild { service } => podup::autostart::rebuild_quadlet(
			&podup::autostart::RealSystemCtl,
			&project,
			service.as_deref(),
		),
	}
}

/// The compose file as the operator's active profiles select it.
///
/// Quadlet mode writes one unit per service and start mode resolves the
/// single container the project has, so both need the file the profiles
/// select: a service behind an inactive profile is not part of the project
/// the operator asked for.
fn selected_services(file: &ComposeFile, profiles: &[String]) -> ComposeFile {
	let mut selected = file.clone();
	podup::retain_active_profiles(&mut selected, profiles);
	selected
}

/// The compose file a Quadlet install writes units from, as the profiles select
/// it. The refusal is checked on the whole file first: the profile filter could
/// drop the service that declares, and the install would then write the
/// networks podup generated for it with nothing that explains them.
fn quadlet_selected(file: &ComposeFile, profiles: &[String]) -> podup::Result<ComposeFile> {
	podup::quadlet::refuse_unexportable(file)?;
	Ok(selected_services(file, profiles))
}

/// The service-mode unit options for what the CLI resolved: the executable,
/// the compose files, the project, the base directory and the globals that
/// travel with the unit.
///
/// Split out of [`dispatch`] so the wiring between the CLI's flags and the
/// generated unit can be checked without installing anything.
fn service_unit_opts(
	env: &AutostartEnv<'_>,
	compose_files: &[PathBuf],
	project: &str,
	base_dir: &std::path::Path,
	file: &ComposeFile,
) -> podup::Result<podup::autostart::ServiceUnitOpts> {
	// systemd has no relative-path context, so resolve the exe, every compose
	// file, and the working directory to absolute paths the unit can embed.
	let exe = std::env::current_exe()
		.map_err(|e| ComposeError::Autostart(format!("cannot locate the podup executable: {e}")))?;
	let exe = podup::shown_path(&exe);
	let mut abs_files = Vec::with_capacity(compose_files.len());
	for f in compose_files {
		abs_files.push(podup::shown_canonical(f).map_err(|e| {
			ComposeError::Autostart(format!("cannot resolve compose file {}: {e}", f.display()))
		})?);
	}
	let working_dir = podup::shown_path(base_dir);
	// The project directory, absolute, when the operator selected one. The
	// unit carries it as its working directory, and podup needs the flag too:
	// it resolves relative paths against the compose file's own directory
	// otherwise.
	let project_directory = env
		.project_directory
		.as_ref()
		.map(|dir| podup::shown_path(dir));
	// The longest stop_grace_period in the project. systemd bounds the whole
	// ExecStop independently of what podup does inside it, and its default
	// is 90s, so without this a stack whose slowest container needs longer
	// is killed mid-stop at reboot, while a manual `podup stop` honours it.
	let max_grace = podup::autostart::max_stop_grace_secs(file);
	Ok(
		podup::autostart::ServiceUnitOpts::new(exe, abs_files, project.to_string(), working_dir)
			.with_profiles(env.profile.to_vec())
			.with_env_files(env.env_files.to_vec())
			.with_max_stop_grace_secs(max_grace)
			.with_socket(env.socket.clone())
			.with_project_directory(project_directory),
	)
}

/// The start-mode unit options: the podman binary, the container, the grace
/// period and the socket the unit must talk to.
///
/// Split out of [`dispatch`] for the same reason as [`service_unit_opts`].
fn start_unit_opts(
	env: &AutostartEnv<'_>,
	project: &str,
	container: &str,
	podman: PathBuf,
	file: &ComposeFile,
) -> podup::autostart::StartUnitOpts {
	podup::autostart::StartUnitOpts::new(podman, project.to_string(), container.to_string())
		.with_stop_grace_secs(podup::autostart::max_stop_grace_secs(file))
		.with_socket(env.socket.clone())
}

/// The absolute path to `podman`, looked up on `PATH`. A systemd exec line has
/// no `PATH` of its own, so a bare name in the unit would fail at boot with
/// nothing to point at.
fn resolve_podman() -> podup::Result<PathBuf> {
	let path = std::env::var_os("PATH").ok_or_else(|| {
		ComposeError::Autostart("PATH is not set, so podman cannot be located".to_string())
	})?;
	for dir in std::env::split_paths(&path) {
		let candidate = dir.join("podman");
		if candidate.is_file() {
			return Ok(podup::shown_path(&candidate));
		}
	}
	Err(ComposeError::Autostart(
		"cannot find `podman` on PATH; start mode's unit runs it directly, so it needs an \
		 absolute path at install time"
			.to_string(),
	))
}

/// Refuse to install start mode over a container that is absent or has drifted
/// from the compose file.
///
/// Both refusals are the mode stating its own contract. It restores what Podman
/// holds rather than reconciling, so a missing container means a deploy that
/// never completed, and a hash mismatch means the file has moved on since the
/// container was created. Booting would silently resume the old configuration
/// in the second case, which is the mirror of the `up -d` hazard and worse,
/// because `up -d` at least converges.
async fn precheck_start_mode(
	engine: &podup::Engine,
	file: &ComposeFile,
	container: &str,
) -> podup::Result<()> {
	let (name, service) = file
		.services
		.iter()
		.next()
		.expect("sole_container already established exactly one service");
	let expected = engine.expected_config_hash(service, file)?;
	match engine.container_config_hash(container).await? {
		None => Err(ComposeError::Autostart(format!(
			"start mode needs the container to exist already: no container named \
			 '{container}' for service '{name}'.\n\
			 Start mode resumes what Podman holds and never creates anything, so run \
			 `podup up -d` first, then install."
		))),
		Some(found) if found != expected => Err(ComposeError::Autostart(format!(
			"container '{container}' no longer matches the compose file: it was created from \
			 config {found}, the file now renders {expected}.\n\
			 Start mode restores rather than reconciles, so installing now would boot the old \
			 configuration silently. Run `podup up -d` to bring the container up to date, then \
			 install."
		))),
		Some(_) => Ok(()),
	}
}

#[cfg(test)]
#[path = "autostart_tests.rs"]
mod tests;
