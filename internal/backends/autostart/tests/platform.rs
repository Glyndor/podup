//! Hosts without systemd: install and rebuild refuse before they write, and
//! uninstall and status work from the files on disk alone.

use super::*;
use crate::autostart::install_start;
use crate::autostart::systemd::status::leftover_files;

/// A fake host that reports the given OS and whether `systemctl` is on its PATH.
fn host(os: &'static str, systemctl_found: bool) -> FakeCtl {
	FakeCtl {
		os,
		systemctl_found,
		..FakeCtl::new()
	}
}

#[test]
fn install_refuses_a_host_without_systemd_before_writing_anything() {
	with_env(|root| {
		let cases = [
			(host("windows", true), "available only on Linux"),
			(host("macos", true), "available only on Linux"),
			(host("linux", false), "`systemctl` was not found on PATH"),
		];
		for (sc, expected) in &cases {
			let err = install(sc, &opts(root, "proj", false, true)).expect_err("refused");
			assert!(err.to_string().contains(expected), "{err}");
			let err = install_start(
				sc,
				&StartUnitOpts::new(
					PathBuf::from("/usr/bin/podman"),
					"proj".to_string(),
					"proj-web-1".to_string(),
				),
				false,
				true,
			)
			.expect_err("start mode refused");
			assert!(err.to_string().contains(expected), "{err}");
			assert!(sc.systemctl_log().is_empty(), "{:?}", sc.systemctl_log());
		}
		for sc in [host("windows", true), host("macos", true)] {
			let err = install(&sc, &opts(root, "proj", true, true)).expect_err("dry run refused");
			assert!(err.to_string().contains("available only on Linux"), "{err}");
		}
		assert!(!root.join("systemd").exists(), "nothing was written");
	});
}

#[test]
fn a_dry_run_on_linux_without_systemctl_prints_and_writes_nothing() {
	with_env(|root| {
		let sc = host("linux", false);
		install(&sc, &opts(root, "proj", true, true)).expect("dry run is allowed");
		install_start(
			&sc,
			&StartUnitOpts::new(
				PathBuf::from("/usr/bin/podman"),
				"proj".to_string(),
				"proj-web-1".to_string(),
			),
			true,
			true,
		)
		.expect("dry run start is allowed");
		assert!(sc.systemctl_log().is_empty(), "{:?}", sc.systemctl_log());
		assert!(!root.join("systemd").exists(), "nothing was written");
	});
}

#[test]
fn uninstall_removes_service_files_without_systemd() {
	with_env(|root| {
		let unit = root.join("systemd/user/podup-proj.service");
		let timer = root.join("systemd/user/podup-proj.update.timer");
		install(
			&host("linux", true),
			&opts_with_interval(root, "proj", false, true, "daily"),
		)
		.unwrap();
		assert!(unit.exists() && timer.exists());
		let sc = host("windows", true);
		uninstall(&sc, "proj").expect("uninstall works without systemd");
		assert!(!unit.exists() && !timer.exists(), "files left behind");
		assert!(sc.systemctl_log().is_empty(), "{:?}", sc.systemctl_log());
	});
}

#[test]
fn status_on_a_host_without_systemd_lists_the_leftovers() {
	with_env(|root| {
		install(&host("linux", true), &opts(root, "proj", false, true)).unwrap();
		let sc = host("windows", true);
		crate::autostart::status(&sc, "proj").expect("status runs without systemd");
		assert!(sc.systemctl_log().is_empty(), "{:?}", sc.systemctl_log());
		let left = leftover_files("proj").unwrap();
		assert_eq!(left, vec![root.join("systemd/user/podup-proj.service")]);
	});
}

#[test]
fn a_failed_reload_after_the_write_names_the_files_and_the_way_out() {
	with_env(|root| {
		let sc = FakeCtl {
			fail: true,
			..FakeCtl::new()
		};
		let err = install(&sc, &opts(root, "proj", false, false)).expect_err("reload fails");
		let msg = err.to_string();
		assert!(msg.contains("podup-proj.service"), "{msg}");
		assert!(msg.contains("podup autostart uninstall"), "{msg}");
		assert!(root.join("systemd/user/podup-proj.service").exists());
	});
}
