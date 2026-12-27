//! A service scaled to zero replicas has no unit. A reinstall retires the unit an
//! earlier install wrote for it, and no install starts it.

use super::job_units::owned_unit;
use super::*;

/// `web` is scaled to zero; `api` runs one replica and is the control.
const WEB_ZERO: &str =
	"services:\n  web:\n    image: nginx\n    scale: 0\n  api:\n    image: nginx\n";

#[test]
fn a_reinstall_retires_the_unit_of_a_service_scaled_to_zero() {
	with_env(|root| {
		let dir = root.join("containers/systemd");
		let web = owned_unit(&dir, "proj-web.container", "proj");
		let sc = FakeCtl::new();
		install_quadlet(
			&sc,
			&parse_str(WEB_ZERO).unwrap(),
			"proj",
			Path::new(BASE),
			false,
			false,
		)
		.unwrap();
		assert!(
			!web.exists(),
			"the unit of a service scaled to zero is still there"
		);
		assert!(dir.join("proj-api.container").is_file());
		let calls = sc.log();
		assert!(
			calls.iter().any(|c| c == &["stop", "proj-web.service"]),
			"{calls:?}"
		);
	});
}

#[test]
fn a_fresh_install_starts_nothing_for_a_service_scaled_to_zero() {
	with_env(|root| {
		let sc = FakeCtl::new();
		install_quadlet(
			&sc,
			&parse_str(WEB_ZERO).unwrap(),
			"proj",
			Path::new(BASE),
			false,
			false,
		)
		.unwrap();
		assert!(!root.join("containers/systemd/proj-web.container").exists());
		let calls = sc.log();
		assert!(
			calls.iter().any(|c| c == &["start", "proj-api.service"]),
			"{calls:?}"
		);
		assert!(
			!calls
				.iter()
				.any(|c| c.iter().any(|a| a == "proj-web.service")),
			"{calls:?}"
		);
	});
}
