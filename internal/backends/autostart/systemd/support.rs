//! Whether this host can run the units autostart writes. systemd exists only on
//! Linux, and only where `systemctl` is on `PATH` is there a user manager to ask.
//! Install and rebuild check this before they write anything; uninstall and
//! status do not need systemd and run anywhere.

use std::ffi::OsStr;

use super::super::systemctl::SystemCtl;
use crate::ComposeError;

/// Why autostart cannot run on a host that is `os` (as `std::env::consts::OS`
/// names it), with `systemctl` found or not. `None` when it can. A pure function
/// of its inputs, so every platform's answer is testable on any host.
pub(crate) fn refusal(os: &str, systemctl_found: bool) -> Option<String> {
	if os != "linux" {
		return Some(format!(
			"autostart needs systemd and is available only on Linux; this host runs {os}"
		));
	}
	(!systemctl_found)
		.then(|| "autostart needs systemd, but `systemctl` was not found on PATH".to_string())
}

/// Refuse, before anything is written, a host that cannot run the units. A dry
/// run prints the units and calls no `systemctl`, so only the operating system
/// is judged there; a real run also needs `systemctl` on `PATH`.
pub fn require_systemd<S: SystemCtl>(sc: &S, dry_run: bool) -> crate::Result<()> {
	let systemctl_found = dry_run || sc.systemctl_found();
	match refusal(sc.os(), systemctl_found) {
		Some(why) => Err(ComposeError::Autostart(why)),
		None => Ok(()),
	}
}

/// Whether systemd can answer for units on this host. Without it nothing is
/// running and no unit is known, so stopping and reloading are skipped.
pub(crate) fn has_systemd<S: SystemCtl>(sc: &S) -> bool {
	refusal(sc.os(), sc.systemctl_found()).is_none()
}

/// Whether `name` is a file in one of the directories `path` lists, as a shell
/// finds a command.
pub(super) fn on_path(name: &str, path: &OsStr) -> bool {
	std::env::split_paths(path).any(|dir| dir.join(name).is_file())
}

#[cfg(test)]
#[path = "support_tests.rs"]
mod tests;
