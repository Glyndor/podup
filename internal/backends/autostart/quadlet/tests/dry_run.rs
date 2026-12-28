//! `--dry-run` on rebuild and uninstall: the plan names every action and the
//! stack, the unit folder and the fake systemd log stay exactly as they were.

use super::super::installed::installed_units;
use super::super::{
	plan_rebuild_quadlet, plan_uninstall_quadlet, quadlet_dir, rebuild_quadlet, uninstall_quadlet,
};
use super::*;
use std::collections::BTreeSet;
use std::fs;

/// The recording fake, presented as a host with the given OS and `systemctl`.
struct Host<'a> {
	inner: &'a FakeCtl,
	os: &'static str,
	systemctl_found: bool,
}

impl SystemCtl for Host<'_> {
	fn systemctl(&self, args: &[&str]) -> std::io::Result<Output> {
		self.inner.systemctl(args)
	}

	fn loginctl(&self, args: &[&str]) -> std::io::Result<Output> {
		self.inner.loginctl(args)
	}

	fn cleanup(&self, command: &str) -> std::io::Result<Output> {
		self.inner.cleanup(command)
	}

	fn os(&self) -> &str {
		self.os
	}

	fn systemctl_found(&self) -> bool {
		self.systemctl_found
	}
}

const BUILD_TWO: &str = "services:\n  web:\n    build: .\n  worker:\n    build: .\n";

/// Every file under the quadlet folder with its contents, for an equality check.
fn snapshot() -> BTreeMap<String, Vec<u8>> {
	let mut out = BTreeMap::new();
	let mut pending = vec![quadlet_dir()];
	while let Some(dir) = pending.pop() {
		let Ok(entries) = fs::read_dir(&dir) else {
			continue;
		};
		for entry in entries {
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

/// Systemctl calls that change state. Read-only probes (`is-*`, `show`) are fine.
fn state_changes(fake: &FakeCtl) -> Vec<Vec<String>> {
	fake.log()
		.into_iter()
		.filter(|call| {
			call.first().map(String::as_str) == Some("--user")
				&& call
					.get(1)
					.is_some_and(|verb| !verb.starts_with("is-") && verb != "show")
		})
		.collect()
}

fn install_build_stack() {
	install_quadlet(
		&FakeCtl::new(),
		&parse_str(BUILD).unwrap(),
		"app",
		Path::new(BASE),
		true,
		false,
	)
	.unwrap();
}

#[test]
fn plan_rebuild_names_the_restarts_and_changes_nothing() {
	with_env(|_root| {
		install_build_stack();
		let before = snapshot();
		let fake = FakeCtl::new();
		let lines = plan_rebuild_quadlet(&fake, "app", None).unwrap();
		assert!(
			lines
				.iter()
				.any(|l| l.contains("systemctl --user restart app-web-build.service")),
			"{lines:?}"
		);
		assert!(
			lines
				.iter()
				.any(|l| l.contains("systemctl --user restart app-web.service")),
			"{lines:?}"
		);
		assert!(state_changes(&fake).is_empty(), "{:?}", fake.log());
		assert_eq!(snapshot(), before);
	});
}

#[test]
fn plan_uninstall_names_the_stop_and_removals_and_changes_nothing() {
	with_env(|_root| {
		install_build_stack();
		let before = snapshot();
		let fake = FakeCtl::new();
		let lines = plan_uninstall_quadlet(&fake, "app").unwrap();
		assert!(
			lines
				.iter()
				.any(|l| l.contains("would run: systemctl --user stop")),
			"{lines:?}"
		);
		assert!(
			lines.iter().any(|l| l.contains("would remove")),
			"{lines:?}"
		);
		assert!(state_changes(&fake).is_empty(), "{:?}", fake.log());
		assert_eq!(snapshot(), before);
	});
}

#[test]
fn plan_uninstall_of_an_unknown_project_says_nothing_to_remove() {
	with_env(|_root| {
		let fake = FakeCtl::new();
		let lines = plan_uninstall_quadlet(&fake, "ghost").unwrap();
		assert!(
			lines.iter().any(|l| l.contains("nothing to remove")),
			"{lines:?}"
		);
		assert!(state_changes(&fake).is_empty(), "{:?}", fake.log());
	});
}

fn install_stack(compose: &str, project: &str) {
	install_quadlet(
		&FakeCtl::new(),
		&parse_str(compose).unwrap(),
		project,
		Path::new(BASE),
		true,
		false,
	)
	.unwrap();
}

#[test]
fn plan_rebuild_of_an_unknown_service_gives_the_real_error_and_no_restart() {
	with_env(|_root| {
		install_stack(BUILD_TWO, "app");
		let real = rebuild_quadlet(&FakeCtl::new(), "app", Some("db"))
			.unwrap_err()
			.to_string();
		let fake = FakeCtl::new();
		let planned = plan_rebuild_quadlet(&fake, "app", Some("db"))
			.unwrap_err()
			.to_string();
		assert_eq!(planned, real);
		assert!(planned.contains("has no build unit"), "{planned}");
		assert!(
			planned.contains("web") && planned.contains("worker"),
			"{planned}"
		);
		assert!(state_changes(&fake).is_empty(), "{:?}", fake.log());
	});
}

#[test]
fn plan_rebuild_of_a_project_without_units_refuses_as_the_real_rebuild_does() {
	with_env(|_root| {
		let real = rebuild_quadlet(&FakeCtl::new(), "ghost", None)
			.unwrap_err()
			.to_string();
		let fake = FakeCtl::new();
		let planned = plan_rebuild_quadlet(&fake, "ghost", None)
			.unwrap_err()
			.to_string();
		assert_eq!(planned, real);
		assert!(planned.contains("must be installed first"), "{planned}");
		assert!(state_changes(&fake).is_empty(), "{:?}", fake.log());
	});
}

#[test]
fn plan_uninstall_refuses_a_foreign_drop_in_as_the_real_uninstall_does() {
	with_env(|root| {
		install_build_stack();
		let dir = root.join("systemd/user/app-web.service.d");
		fs::create_dir_all(&dir).unwrap();
		fs::set_permissions(&dir, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
		let drop_in = dir.join("50-podup-ownership.conf");
		fs::write(&drop_in, "# podup-owner: other\n[Service]\n").unwrap();
		let before = snapshot();
		let real = uninstall_quadlet(&FakeCtl::new(), "app")
			.unwrap_err()
			.to_string();
		assert!(real.contains("belongs to project 'other'"), "{real}");
		let fake = FakeCtl::new();
		let planned = plan_uninstall_quadlet(&fake, "app")
			.unwrap_err()
			.to_string();
		assert_eq!(planned, real);
		assert!(state_changes(&fake).is_empty(), "{:?}", fake.log());
		assert_eq!(snapshot(), before);
		assert!(drop_in.exists());
	});
}

#[test]
fn plan_uninstall_without_systemd_names_each_unit_and_no_stop_or_reload() {
	with_env(|_root| {
		install_build_stack();
		let inner = FakeCtl::new();
		let host = Host {
			inner: &inner,
			os: "linux",
			systemctl_found: false,
		};
		let lines = plan_uninstall_quadlet(&host, "app").unwrap();
		assert_eq!(
			lines.first().map(String::as_str),
			Some("# no systemd on this host, so no service would be stopped"),
			"{lines:?}"
		);
		let units = installed_units("app").unwrap();
		let removals = lines
			.iter()
			.filter(|l| l.starts_with("# would remove ") && !l.contains(".d/"))
			.count();
		assert_eq!(removals, units.len(), "{lines:?}");
		assert!(
			!lines
				.iter()
				.any(|l| l.starts_with("# would run") || l.starts_with("# would write drop-in")),
			"{lines:?}"
		);
		assert!(inner.log().is_empty(), "{:?}", inner.log());
	});
}

/// Every file under the fake home, with its contents, for a before-and-after comparison.
fn whole_tree(root: &Path) -> BTreeMap<String, Vec<u8>> {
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

/// Plants this project's drop-in on `service`, the way an earlier install left it.
fn owned_drop_in(root: &Path, service: &str, owner: &str) -> std::path::PathBuf {
	let dir = root.join("systemd/user").join(format!("{service}.d"));
	fs::create_dir_all(&dir).unwrap();
	fs::set_permissions(&dir, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
	let path = dir.join("50-podup-ownership.conf");
	fs::write(&path, format!("# podup-owner: {owner}\n[Service]\n")).unwrap();
	path
}

/// Asserts the named files match the real change: every file that appeared, vanished or changed is
/// named, and every file named as removed really vanished. A drop-in written and then removed nets
/// nothing, so a name for a written drop-in is accepted without a change.
fn assert_plan_matches(
	before: &BTreeMap<String, Vec<u8>>,
	after: &BTreeMap<String, Vec<u8>>,
	lines: &[String],
	root: &Path,
) {
	let changed: BTreeSet<String> = before
		.keys()
		.chain(after.keys())
		.filter(|key| before.get(*key) != after.get(*key))
		.cloned()
		.collect();
	let mut named: BTreeSet<String> = BTreeSet::new();
	let mut removed: BTreeSet<String> = BTreeSet::new();
	let mut written: BTreeSet<String> = BTreeSet::new();
	for line in lines {
		if let Some(path) = line.strip_prefix("# would remove ") {
			named.insert(path.to_owned());
			removed.insert(path.to_owned());
		} else if let Some(rel) = line.strip_prefix("# would write drop-in ") {
			let path = root.join("systemd/user").join(rel).display().to_string();
			named.insert(path.clone());
			written.insert(path);
		}
	}
	assert!(
		changed.is_subset(&named),
		"changed but not named: {:?}\n{lines:?}",
		changed.difference(&named).collect::<Vec<_>>()
	);
	let allowed: BTreeSet<String> = changed.union(&written).cloned().collect();
	assert!(
		removed.is_subset(&allowed),
		"named as removed but unchanged: {:?}\n{lines:?}",
		removed.difference(&allowed).collect::<Vec<_>>()
	);
}

fn host(fake: &FakeCtl, systemd: bool) -> Host<'_> {
	Host {
		inner: fake,
		os: "linux",
		systemctl_found: systemd,
	}
}

#[test]
fn the_plan_names_every_file_the_real_quadlet_uninstall_changes_with_systemd() {
	with_env(|root| {
		install_stack(BUILD, "app");
		let owned = owned_drop_in(root, "app-web.service", "app");
		let fake = FakeCtl::new();
		let before = whole_tree(root);
		let lines = plan_uninstall_quadlet(&host(&fake, true), "app").unwrap();
		uninstall_quadlet(&host(&fake, true), "app").unwrap();
		let after = whole_tree(root);
		assert_plan_matches(&before, &after, &lines, root);
		let owned_line = format!("# would remove {}", owned.display());
		assert!(lines.contains(&owned_line), "{lines:?}");
		assert!(!owned.exists());
	});
}

#[test]
fn the_plan_names_every_file_the_real_quadlet_uninstall_changes_without_systemd() {
	with_env(|root| {
		install_stack(BUILD, "app");
		let owned = owned_drop_in(root, "app-web.service", "app");
		let fake = FakeCtl::new();
		let before = whole_tree(root);
		let lines = plan_uninstall_quadlet(&host(&fake, false), "app").unwrap();
		uninstall_quadlet(&host(&fake, false), "app").unwrap();
		let after = whole_tree(root);
		assert_plan_matches(&before, &after, &lines, root);
		let owned_line = format!("# would remove {}", owned.display());
		assert!(lines.contains(&owned_line), "{lines:?}");
		assert!(!owned.exists());
	});
}

#[test]
fn without_systemd_a_foreign_drop_in_is_neither_named_nor_removed() {
	with_env(|root| {
		install_stack(BUILD, "app");
		let foreign = owned_drop_in(root, "app-web.service", "other");
		let fake = FakeCtl::new();
		let before = whole_tree(root);
		let lines = plan_uninstall_quadlet(&host(&fake, false), "app").unwrap();
		uninstall_quadlet(&host(&fake, false), "app").unwrap();
		let after = whole_tree(root);
		assert_plan_matches(&before, &after, &lines, root);
		assert!(
			!lines
				.iter()
				.any(|l| l.contains(&foreign.display().to_string())),
			"{lines:?}"
		);
		assert!(foreign.exists());
	});
}

#[test]
fn the_plan_of_a_rebuild_names_no_file_and_the_real_rebuild_changes_none() {
	with_env(|root| {
		install_build_stack();
		let before = whole_tree(root);
		let fake = FakeCtl::new();
		let lines = plan_rebuild_quadlet(&fake, "app", None).unwrap();
		rebuild_quadlet(&fake, "app", None).unwrap();
		let after = whole_tree(root);
		assert_eq!(before, after);
		assert!(
			!lines
				.iter()
				.any(|l| l.starts_with("# would remove") || l.starts_with("# would write")),
			"{lines:?}"
		);
	});
}
