//! Hosts without systemd in quadlet mode: install and rebuild refuse before they
//! write, and uninstall removes the units and their owned drop-ins without
//! calling systemd.

use super::*;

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

#[test]
fn install_and_rebuild_refuse_on_windows_before_writing() {
	with_env(|root| {
		let inner = FakeCtl::new();
		let host = Host {
			inner: &inner,
			os: "windows",
			systemctl_found: true,
		};
		let file = parse_str(IMG).unwrap();
		let err = install_quadlet(&host, &file, "proj", Path::new(BASE), false, true)
			.expect_err("dry run refused");
		assert!(err.to_string().contains("available only on Linux"), "{err}");
		let err = install_quadlet(&host, &file, "proj", Path::new(BASE), false, false)
			.expect_err("install refused");
		assert!(err.to_string().contains("available only on Linux"), "{err}");
		let err = rebuild_quadlet(&host, "proj", None).expect_err("rebuild refused");
		assert!(err.to_string().contains("available only on Linux"), "{err}");
		assert!(inner.log().is_empty(), "{:?}", inner.log());
		assert!(!root.join("containers").exists(), "nothing was written");
	});
}

#[test]
fn uninstall_removes_the_units_and_drop_ins_without_systemd() {
	with_env(|root| {
		install_quadlet(
			&FakeCtl::new(),
			&parse_str(IMG).unwrap(),
			"proj",
			Path::new(BASE),
			true,
			false,
		)
		.unwrap();
		let unit = root.join("containers/systemd/proj-web.container");
		let drop_in = root.join(format!(
			"systemd/user/proj-web.service.d/{}",
			crate::quadlet::DROP_IN_NAME
		));
		assert!(unit.exists() && drop_in.exists());
		let inner = FakeCtl::new();
		let host = Host {
			inner: &inner,
			os: "windows",
			systemctl_found: true,
		};
		uninstall_quadlet(&host, "proj").expect("uninstall works without systemd");
		assert!(!unit.exists(), "unit left behind");
		assert!(!drop_in.exists(), "owned drop-in left behind");
		assert!(inner.log().is_empty(), "{:?}", inner.log());
	});
}
