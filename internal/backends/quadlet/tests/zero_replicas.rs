//! A service scaled to zero replicas runs no container, so the export writes no
//! unit, env file or build unit for it. A service that depends on it gets no
//! ordering towards it, and a service that shares its namespace names no unit or
//! container of it. Both shapes of the export agree.

use std::path::Path;

use crate::parse_str;
use crate::quadlet::tests::unit_named;
use crate::quadlet::{generate_at, generate_for_autostart, QuadletOutput};

/// `web` has a build, an environment value and the given scale line; `api` runs
/// one replica and is the control.
fn compose(scale: &str) -> String {
	format!(
		"services:\n  web:\n    build: .\n    image: web:1\n    {scale}\n    environment:\n      MODE: x\n  api:\n    image: nginx\n"
	)
}

/// The two spellings of zero replicas.
const ZERO: [&str; 2] = ["scale: 0", "deploy:\n      replicas: 0"];

fn both_shapes(yaml: &str) -> [QuadletOutput; 2] {
	let file = parse_str(yaml).unwrap();
	let base = Path::new("/srv/app");
	[
		generate_at(&file, "proj", base),
		generate_for_autostart(&file, "proj", base),
	]
}

#[test]
fn a_service_scaled_to_zero_gets_no_unit_in_either_shape() {
	for scale in ZERO {
		for out in both_shapes(&compose(scale)) {
			let names: Vec<&str> = out.units.iter().map(|u| u.filename.as_str()).collect();
			for gone in ["proj-web.container", "proj-web.build", "proj-web.podup.env"] {
				assert!(
					!names.contains(&gone),
					"{gone} is written for {scale}: {names:?}"
				);
			}
			assert!(names.contains(&"proj-api.container"), "{names:?}");
		}
	}
}

#[test]
fn a_service_scaled_to_one_keeps_its_units() {
	for out in both_shapes(&compose("scale: 1")) {
		let names: Vec<&str> = out.units.iter().map(|u| u.filename.as_str()).collect();
		for kept in [
			"proj-web.container",
			"proj-web.podup.env",
			"proj-api.container",
		] {
			assert!(names.contains(&kept), "{kept} is missing: {names:?}");
		}
	}
}

#[test]
fn a_service_scaled_to_zero_is_named_in_a_warning() {
	for scale in ZERO {
		for out in both_shapes(&compose(scale)) {
			assert!(
				out.warnings
					.iter()
					.any(|w| w.starts_with("web: scale/replicas is 0")),
				"no warning names web for {scale}: {:?}",
				out.warnings
			);
		}
	}
}

#[test]
fn a_service_scaled_to_one_gets_no_zero_replica_warning() {
	for out in both_shapes(&compose("scale: 1")) {
		assert!(
			out.warnings
				.iter()
				.all(|w| !w.starts_with("web: scale/replicas")),
			"{:?}",
			out.warnings
		);
	}
}

/// `api` depends on `web`, which is scaled by `scale`.
fn depends_on_web(scale: &str) -> String {
	format!(
		"services:\n  web:\n    image: nginx\n    {scale}\n  api:\n    image: nginx\n    depends_on: [web]\n"
	)
}

#[test]
fn a_unit_does_not_order_against_a_service_scaled_to_zero() {
	for scale in ZERO {
		for out in both_shapes(&depends_on_web(scale)) {
			let api = &unit_named(&out, "proj-api.container").contents;
			assert!(
				!api.contains("proj-web"),
				"api still names web for {scale}: {api}"
			);
			assert!(
				out.warnings
					.iter()
					.any(|w| w.starts_with("api: depends on 'web'")),
				"no warning names api and web for {scale}: {:?}",
				out.warnings
			);
		}
	}
}

#[test]
fn a_unit_orders_against_a_dependency_with_one_replica() {
	for out in both_shapes(&depends_on_web("scale: 1")) {
		let api = &unit_named(&out, "proj-api.container").contents;
		assert!(api.contains("After=proj-web.service"), "{api}");
		assert!(api.contains("Requires=proj-web.service"), "{api}");
	}
}

/// `api` shares a namespace with `web`, which is scaled to zero.
fn shares_namespace_with_web(line: &str) -> String {
	format!(
		"services:\n  web:\n    image: nginx\n    scale: 0\n  api:\n    image: nginx\n    {line}\n"
	)
}

#[test]
fn a_dependant_names_no_unit_or_container_of_a_donor_scaled_to_zero() {
	for line in [
		"network_mode: \"service:web\"",
		"ipc: \"service:web\"",
		"pid: \"service:web\"",
	] {
		for out in both_shapes(&shares_namespace_with_web(line)) {
			let api = &unit_named(&out, "proj-api.container").contents;
			assert!(
				!api.contains("proj-web"),
				"api still names web for {line}: {api}"
			);
			assert!(
				out.warnings
					.iter()
					.any(|w| w.starts_with("api: shares the namespace of 'web'")),
				"no warning names api and web for {line}: {:?}",
				out.warnings
			);
		}
	}
}

/// `web` builds `myapp:1` and is scaled to zero; `api` runs `image`.
fn builds_web_for(image: &str) -> String {
	format!(
		"services:\n  web:\n    build: .\n    image: myapp:1\n    scale: 0\n  api:\n    image: {image}\n"
	)
}

#[test]
fn a_zero_replica_build_is_named_when_another_service_runs_its_image() {
	for out in both_shapes(&builds_web_for("myapp:1")) {
		assert!(
			out.warnings.iter().any(|w| w.starts_with(
				"web: scale/replicas is 0, so its build of image 'myapp:1' is not exported"
			) && w.contains("api runs")),
			"no warning names web and api: {:?}",
			out.warnings
		);
	}
}

#[test]
fn a_zero_replica_build_is_not_named_when_no_service_runs_its_image() {
	for out in both_shapes(&builds_web_for("nginx")) {
		assert!(
			out.warnings.iter().all(|w| !w.contains("is not exported")),
			"{:?}",
			out.warnings
		);
	}
}

/// The service scaled to zero is named by exactly one warning: the unit is not
/// written, and the warning is the only trace the export leaves of it.
#[test]
fn a_service_scaled_to_zero_is_named_by_exactly_one_warning() {
	for scale in ZERO {
		for out in both_shapes(&compose(scale)) {
			let named = out
				.warnings
				.iter()
				.filter(|w| w.starts_with("web:"))
				.count();
			assert_eq!(named, 1, "for {scale}: {:?}", out.warnings);
		}
	}
}
