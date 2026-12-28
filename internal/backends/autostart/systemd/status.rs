//! `podup autostart status`: the network-ordering probe (`#1616`), the linger /
//! session snapshot, the unit file's on-disk state, and the rendering that
//! turns all of that into the `status` table.

use std::path::PathBuf;

use super::super::guards::{current_user, linger_enabled};
use super::super::install::detect::{installed_mode, InstalledMode};
use super::super::paths::{file_mode, unit_dir, unit_file_name, unit_path};
use super::super::quadlet::{installed_units, quadlet_dir};
use super::super::unit_files::owner::{legacy_role_for, Role};
use super::super::unit_files::service::{
	legacy_update_service_file_name, legacy_update_timer_file_name, update_service_file_name,
	update_timer_file_name,
};
use super::support::refusal;

/// Whether the network-ordering the generated units declare is real.
///
/// `Wants=`/`After=` naming a unit systemd cannot load is dropped silently:
/// `LoadState` reads `not-found`, the dependent starts clean, and nothing
/// reaches the journal. So a unit file can say it waits for the network while
/// waiting for nothing, and the only way to tell is to ask.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetworkWait {
	/// systemd loaded the shim, so the ordering the unit declares takes effect.
	Loaded,
	/// No such unit (a Podman package that leaves the shim out), so the
	/// ordering in every autostart unit is inert.
	NotFound,
	/// `systemctl` could not be asked, or answered something unrecognised.
	/// Carried rather than collapsed into `NotFound`: "we could not tell" and
	/// "it is not there" are different answers and only one is a problem.
	Unknown(String),
}

/// A snapshot of the autostart unit's state, gathered for `status`.
pub struct StatusReport {
	/// Which autostart mode is installed: the single service-mode unit, the
	/// per-service quadlet units, or nothing.
	pub mode: InstalledMode,
	/// Absolute path to where the unit file would live (service mode), or the
	/// directory the project's quadlet units live in (quadlet mode).
	pub unit_path: PathBuf,
	/// Whether the unit file (service mode) or any unit the project owns
	/// (quadlet mode) exists on disk.
	pub unit_exists: bool,
	/// How many units the project owns. One in service mode, one per service
	/// (plus the networks and volumes) in quadlet mode.
	pub unit_count: usize,
	/// The unit file's permission bits (Unix only), when it exists.
	pub unit_mode: Option<u32>,
	/// `systemctl --user is-active` output (e.g. `active`, `inactive`, `failed`).
	pub is_active: String,
	/// `systemctl --user is-enabled` output (e.g. `enabled`, `disabled`).
	pub is_enabled: String,
	/// Whether linger is enabled for the current user.
	pub linger: bool,
	/// Whether `XDG_RUNTIME_DIR` is set (a user session is present).
	pub runtime_dir: bool,
	/// Whether the network shim the generated units order against is loadable.
	pub network_wait: NetworkWait,
}

/// The unit every autostart mode orders against, so the name lives in one place.
pub(crate) const NETWORK_SHIM: &str = "podman-user-wait-network-online.service";

/// Run a `systemctl --user` query that reports state through its stdout (e.g.
/// `is-active`, `is-enabled`); these exit non-zero for the negative answer, so
/// the trimmed stdout is the report regardless of exit status.
fn query<S: super::super::systemctl::SystemCtl>(sc: &S, arg: &str, unit_name: &str) -> String {
	match sc.systemctl(&[arg, unit_name]) {
		Ok(out) => {
			let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
			if s.is_empty() {
				"unknown".to_string()
			} else {
				s
			}
		}
		Err(e) => format!("unknown ({e})"),
	}
}

/// Ask systemd whether the network shim is loadable.
///
/// **The exit code is not the signal, and must not be used as one.** Measured
/// 2026-08-30 and again 2026-11-22 on Podman 6.2.0, rootless: `systemctl --user
/// show <unit> -p LoadState` exits **0 for a unit that does not exist** just as
/// it does for one that does, printing `LoadState=not-found` in the first case
/// and `LoadState=loaded` in the second. A guard branching on the status would
/// report the shim as fine while it is missing, which is the same vacuous check
/// this function exists to replace.
///
/// That differs from the two verbs the rest of this status uses: `is-active`
/// and `is-enabled` both exit **4** for an unknown unit. Two conventions, one
/// module, so the difference is stated here rather than left to be rediscovered.
fn network_wait_state<S: super::super::systemctl::SystemCtl>(sc: &S) -> NetworkWait {
	let out = match sc.systemctl(&["show", NETWORK_SHIM, "-p", "LoadState"]) {
		Ok(out) => out,
		Err(e) => return NetworkWait::Unknown(format!("systemctl show failed: {e}")),
	};
	let text = String::from_utf8_lossy(&out.stdout);
	let Some(state) = text
		.lines()
		.find_map(|l| l.trim().strip_prefix("LoadState="))
	else {
		return NetworkWait::Unknown("systemctl show printed no LoadState".to_string());
	};
	match state.trim() {
		"loaded" => NetworkWait::Loaded,
		"not-found" => NetworkWait::NotFound,
		other => NetworkWait::Unknown(other.to_string()),
	}
}

/// Fold the answers of several units into one word.
///
/// Every unit answering the same is that word; units that disagree are
/// `mixed`, which is what a project with some services up and some down is.
fn aggregate(values: &[String]) -> String {
	match values.split_first() {
		None => "unknown".to_string(),
		Some((first, rest)) if rest.iter().all(|v| v == first) => first.clone(),
		Some(_) => "mixed".to_string(),
	}
}

/// The systemd services a project's own quadlet units derive: one per
/// `.container` unit.
fn quadlet_services(units: &[PathBuf]) -> Vec<String> {
	units
		.iter()
		.filter_map(|p| p.file_name().and_then(|n| n.to_str()))
		.filter_map(|n| n.strip_suffix(".container"))
		.map(|stem| format!("{stem}.service"))
		.collect()
}

/// Gather the autostart status for a project, going through the [`SystemCtl`](crate::autostart::SystemCtl) seam
/// so it is testable without a live systemd.
///
/// The installed mode decides what is asked about: service mode has one unit
/// named after the project, quadlet mode has one unit per service. Asking only
/// about the service-mode unit reported a quadlet install as not installed at
/// all, however healthy it was.
///
/// An error when the unit directory holds an entry for this project that is
/// not a regular file: the scan cannot read it, and reporting a unit list the
/// scan never established would be a worse answer than the refusal.
pub fn collect_status<S: super::super::systemctl::SystemCtl>(
	sc: &S,
	project: &str,
) -> crate::Result<StatusReport> {
	match installed_mode(project)? {
		InstalledMode::Quadlet => collect_quadlet_status(sc, project),
		_ => Ok(collect_service_status(sc, project)),
	}
}

/// The status of a service-mode (or absent) install: one unit, named after the
/// project.
fn collect_service_status<S: super::super::systemctl::SystemCtl>(
	sc: &S,
	project: &str,
) -> StatusReport {
	let unit_name = unit_file_name(project);
	let path = unit_path(project);
	let unit_exists = path.exists();
	StatusReport {
		mode: if unit_exists {
			InstalledMode::Service
		} else {
			InstalledMode::None
		},
		unit_count: usize::from(unit_exists),
		unit_mode: if unit_exists { file_mode(&path) } else { None },
		unit_exists,
		unit_path: path,
		is_active: query(sc, "is-active", &unit_name),
		is_enabled: query(sc, "is-enabled", &unit_name),
		linger: current_user().is_some_and(|u| linger_enabled(sc, &u)),
		runtime_dir: std::env::var_os("XDG_RUNTIME_DIR").is_some_and(|s| !s.is_empty()),
		network_wait: network_wait_state(sc),
	}
}

/// The status of a quadlet-mode install: the units this project owns, and the
/// services they derive.
fn collect_quadlet_status<S: super::super::systemctl::SystemCtl>(
	sc: &S,
	project: &str,
) -> crate::Result<StatusReport> {
	let units = installed_units(project)?;
	let services = quadlet_services(&units);
	let actives: Vec<String> = services
		.iter()
		.map(|service| query(sc, "is-active", service))
		.collect();
	let enabled: Vec<String> = services
		.iter()
		.map(|service| query(sc, "is-enabled", service))
		.collect();
	Ok(StatusReport {
		mode: InstalledMode::Quadlet,
		unit_path: quadlet_dir(),
		unit_exists: !units.is_empty(),
		unit_count: units.len(),
		unit_mode: units.first().and_then(|p| file_mode(p)),
		is_active: aggregate(&actives),
		is_enabled: aggregate(&enabled),
		linger: current_user().is_some_and(|u| linger_enabled(sc, &u)),
		runtime_dir: std::env::var_os("XDG_RUNTIME_DIR").is_some_and(|s| !s.is_empty()),
		network_wait: network_wait_state(sc),
	})
}

/// The files an earlier install left for `project`, which `uninstall` removes: the
/// service-mode unit and its update pair, the legacy pair when it is this project's,
/// and the quadlet units. Read from disk only, so it runs without systemd.
pub(crate) fn leftover_files(project: &str) -> crate::Result<Vec<PathBuf>> {
	let dir = unit_dir();
	let mut files: Vec<PathBuf> = [
		unit_path(project),
		dir.join(update_service_file_name(project)),
		dir.join(update_timer_file_name(project)),
	]
	.into_iter()
	.filter(|path| path.exists())
	.collect();
	for (name, role) in [
		(legacy_update_timer_file_name(project), Role::UpdateTimer),
		(
			legacy_update_service_file_name(project),
			Role::UpdateService,
		),
	] {
		let path = dir.join(name);
		if legacy_role_for(&path, project) == Some(role) {
			files.push(path);
		}
	}
	files.extend(installed_units(project)?);
	Ok(files)
}

/// `status` on a host that cannot run systemd: autostart is not supported here, and
/// the files an earlier version left are listed, since `uninstall` removes them.
fn status_without_systemd(project: &str, why: &str) -> crate::Result<()> {
	let row = |label: &str, value: &str| -> crate::Result<()> {
		Ok(crate::ui::print_labelled(label, value)?)
	};
	row("autostart", &format!("not supported here: {why}"))?;
	let files = leftover_files(project)?;
	if files.is_empty() {
		return row("left over", "none");
	}
	for path in &files {
		row("left over", &path.display().to_string())?;
	}
	row("uninstall", "podup autostart uninstall")
}

/// Print the autostart status for a project.
pub fn status<S: super::super::systemctl::SystemCtl>(sc: &S, project: &str) -> crate::Result<()> {
	if let Some(why) = refusal(sc.os(), sc.systemctl_found()) {
		return status_without_systemd(project, &why);
	}
	let r = collect_status(sc, project)?;
	// Every line here is a yes/no an operator is scanning for, and the whole
	// screen was one colour, so "is it actually running?" meant reading six
	// labels to find the one word that answers it. The label is scaffolding
	// (dimmed); the value carries the meaning (tinted by what it says).
	let row = |label: &str, value: &str| -> crate::Result<()> {
		Ok(crate::ui::print_labelled(label, value)?)
	};
	match r.mode {
		// Quadlet mode has no unit named after the project: the units live in
		// the quadlet directory, one per service, and the count is what says
		// how much of the project is installed.
		InstalledMode::Quadlet => row(
			"units",
			&format!("{} ({} file(s))", r.unit_path.display(), r.unit_count),
		)?,
		_ => row("unit", &r.unit_path.display().to_string())?,
	}
	row("installed", if r.unit_exists { "yes" } else { "no" })?;
	if let Some(mode) = r.unit_mode {
		row("mode", &format!("{:04o}", mode & 0o7777))?;
	}
	// With no unit file on disk, systemd's answers to both questions are the same
	// negative the `installed: no` line above already gave, and neither is a
	// failure, but `is-enabled` returns the word `not-found`, which the status
	// vocabulary reads as an error and paints red. So an uninstalled project
	// reported one dim `no` and one red `not-found` about the same unit.
	//
	// A unit that *is* on disk while systemd still cannot find it stays red: that
	// is a genuinely broken install, and the two cases must not look alike.
	if r.unit_exists {
		row("active", &r.is_active)?;
		row("enabled", &r.is_enabled)?;
	} else {
		crate::ui::print_labelled_neutral("active", &r.is_active)?;
		crate::ui::print_labelled_neutral("enabled", &r.is_enabled)?;
	}
	row("linger", if r.linger { "enabled" } else { "disabled" })?;
	// Prose for the same reason the session line is prose: "not-found" alone
	// would read as a broken install rather than as the ordering being inert,
	// and the operator needs to be told what it costs and what fixes it.
	match &r.network_wait {
		NetworkWait::Loaded => crate::ui::print_labelled_with(
			"network wait",
			&format!("{NETWORK_SHIM} is loaded"),
			Some(true),
		)?,
		NetworkWait::NotFound => crate::ui::print_labelled_with(
			"network wait",
			&format!(
				"{NETWORK_SHIM} is not loadable, so the unit's network ordering \
				 is dropped silently"
			),
			Some(false),
		)?,
		NetworkWait::Unknown(why) => {
			crate::ui::print_labelled_neutral("network wait", &format!("unknown ({why})"))?
		}
	}
	// Prose, not a state word, so the meaning is stated rather than inferred.
	crate::ui::print_labelled_with(
		"session",
		if r.runtime_dir {
			"XDG_RUNTIME_DIR set"
		} else {
			"XDG_RUNTIME_DIR unset (systemctl --user needs a user session)"
		},
		Some(r.runtime_dir),
	)?;
	Ok(())
}
