//! `--dry-run` of the service-mode uninstall: the plan names what the real
//! uninstall would do, on a host with or without systemd, and changes nothing.

use super::super::unit_files::paths::unit_file_name;
use super::super::unit_files::service::{
	legacy_update_service_file_name, legacy_update_timer_file_name, update_service_file_name,
	update_timer_file_name,
};
use super::*;
use crate::autostart::plan_uninstall;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;

/// A fake host with no `systemctl` on its `PATH`.
fn no_systemd() -> FakeCtl {
	FakeCtl {
		systemctl_found: false,
		..FakeCtl::new()
	}
}

/// Systemctl calls that change state. Read-only probes (`is-*`, `show`) are fine.
fn state_changes(fake: &FakeCtl) -> Vec<Vec<String>> {
	fake.systemctl_log()
		.into_iter()
		.filter(|call| {
			call.first().map(String::as_str) == Some("--user")
				&& call
					.get(1)
					.is_some_and(|verb| !verb.starts_with("is-") && verb != "show")
		})
		.collect()
}

fn unit_folder(root: &Path) -> std::path::PathBuf {
	let dir = root.join("systemd/user");
	fs::create_dir_all(&dir).unwrap();
	dir
}

#[test]
fn plan_uninstall_without_systemd_and_without_the_main_unit_says_so_and_reloads_nothing() {
	with_env(|root| {
		let fake = no_systemd();
		let lines = plan_uninstall(&fake, "proj").unwrap();
		assert_eq!(
			lines.first().map(String::as_str),
			Some("# no systemd on this host, so no service would be stopped"),
			"{lines:?}"
		);
		let absent = root.join("systemd/user/podup-proj.service");
		let expected = format!("# no unit file at {} (already removed)", absent.display());
		assert!(lines.contains(&expected), "{lines:?}");
		assert!(
			!lines.iter().any(|l| l.contains("daemon-reload")),
			"{lines:?}"
		);
		assert!(
			state_changes(&fake).is_empty(),
			"{:?}",
			fake.systemctl_log()
		);
	});
}

#[test]
fn plan_uninstall_leaves_another_projects_legacy_timer_alone() {
	with_env(|root| {
		let dir = unit_folder(root);
		let legacy = dir.join("podup-proj-update.timer");
		// The name is this project's legacy name, but the file says another project made it.
		fs::write(
			&legacy,
			"[Unit]\nDescription=podup other auto-update timer\n",
		)
		.unwrap();
		let fake = FakeCtl::new();
		let lines = plan_uninstall(&fake, "proj").unwrap();
		assert!(
			!lines.iter().any(|l| l.contains("podup-proj-update.timer")),
			"the legacy timer belongs to 'other', not 'proj': {lines:?}"
		);
		assert!(
			state_changes(&fake).is_empty(),
			"{:?}",
			fake.systemctl_log()
		);
		assert!(legacy.exists());

		// Control: the same name with this project's own description is planned.
		fs::write(
			&legacy,
			"[Unit]\nDescription=podup proj auto-update timer\n",
		)
		.unwrap();
		let lines = plan_uninstall(&FakeCtl::new(), "proj").unwrap();
		assert!(
			lines
				.iter()
				.any(|l| l == &format!("# would remove the legacy unit {}", legacy.display())),
			"{lines:?}"
		);
	});
}

#[test]
fn plan_uninstall_without_systemd_removes_the_timer_pair_and_disables_nothing() {
	with_env(|root| {
		let dir = unit_folder(root);
		let service = dir.join("podup-proj.update.service");
		let timer = dir.join("podup-proj.update.timer");
		fs::write(&service, "[Unit]\nDescription=podup proj auto-update\n").unwrap();
		fs::write(&timer, "[Unit]\nDescription=podup proj auto-update timer\n").unwrap();
		let fake = no_systemd();
		let lines = plan_uninstall(&fake, "proj").unwrap();
		for path in [&service, &timer] {
			let expected = format!("# would remove {}", path.display());
			assert!(lines.contains(&expected), "{lines:?}");
		}
		assert!(
			!lines.iter().any(|l| l.contains("disable --now")),
			"{lines:?}"
		);
		assert!(
			!lines.iter().any(|l| l.contains("daemon-reload")),
			"{lines:?}"
		);
		assert!(
			state_changes(&fake).is_empty(),
			"{:?}",
			fake.systemctl_log()
		);
		assert!(service.exists() && timer.exists());
	});
}

/// Every file under the fake home, with its contents, for a before-and-after comparison.
fn tree(root: &Path) -> BTreeMap<String, Vec<u8>> {
	let mut out = BTreeMap::new();
	let mut pending = vec![root.to_path_buf()];
	while let Some(dir) = pending.pop() {
		for entry in fs::read_dir(&dir).unwrap() {
			let path = entry.unwrap().path();
			if path.is_dir() {
				pending.push(path);
			} else {
				out.insert(path.display().to_string(), fs::read(&path).unwrap());
			}
		}
	}
	out
}

/// The files a plan names as removed, by the lines `plan_uninstall` writes for them.
fn named_removals(lines: &[String]) -> BTreeSet<String> {
	lines
		.iter()
		.filter_map(|l| {
			l.strip_prefix("# would remove the legacy unit ")
				.or_else(|| l.strip_prefix("# would remove "))
		})
		.map(str::to_owned)
		.collect()
}

/// Every file that appeared, vanished or changed content between the two trees.
fn changed(
	before: &BTreeMap<String, Vec<u8>>,
	after: &BTreeMap<String, Vec<u8>>,
) -> BTreeSet<String> {
	before
		.keys()
		.chain(after.keys())
		.filter(|key| before.get(*key) != after.get(*key))
		.cloned()
		.collect()
}

#[test]
fn the_plan_names_every_file_the_real_service_uninstall_changes() {
	with_env(|root| {
		let dir = unit_folder(root);
		for name in [
			unit_file_name("proj"),
			update_service_file_name("proj"),
			update_timer_file_name("proj"),
		] {
			fs::write(dir.join(name), "[Unit]\nDescription=podup proj\n").unwrap();
		}
		fs::write(
			dir.join(legacy_update_service_file_name("proj")),
			"[Unit]\nDescription=podup proj auto-update\n",
		)
		.unwrap();
		fs::write(
			dir.join(legacy_update_timer_file_name("proj")),
			"[Unit]\nDescription=podup proj auto-update timer\n",
		)
		.unwrap();
		let before = tree(root);
		let fake = FakeCtl::new();
		let lines = plan_uninstall(&fake, "proj").unwrap();
		uninstall(&fake, "proj").unwrap();
		let after = tree(root);
		let changed_files = changed(&before, &after);
		let named = named_removals(&lines);
		assert_eq!(named.len(), 5, "{lines:?}");
		assert_eq!(changed_files, named, "{lines:?}");
	});
}
