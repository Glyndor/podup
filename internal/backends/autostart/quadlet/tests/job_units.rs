//! A reinstall keeps the units of a job whose schedule `generate quadlet` still
//! writes. Its timer starts the container, so the install does not retire it as
//! an obsolete unit. A job with no exported schedule gets no such exemption.

use super::*;

/// One service and one job with a schedule, which the export writes.
const WITH_JOB: &str = "services:\n  web:\n    image: nginx\njobs:\n  backup:\n    image: alpine\n    triggers:\n      schedule: ['0 3 * * *']\n";

/// The same job after its schedule was removed: it now runs only on demand.
const MANUAL_JOB: &str = "services:\n  web:\n    image: nginx\njobs:\n  backup:\n    image: alpine\n    triggers: {manual: true}\n";

/// Write a unit file that carries `owner`'s ownership marker, as the install does.
pub(super) fn owned_unit(dir: &Path, name: &str, owner: &str) -> std::path::PathBuf {
	std::fs::create_dir_all(dir).unwrap();
	let path = dir.join(name);
	let body = format!("# podup-owner: {owner}\n[Container]\nImage=alpine\n");
	std::fs::write(&path, body).unwrap();
	path
}

#[test]
fn a_reinstall_keeps_the_units_of_a_job_whose_schedule_is_exported() {
	with_env(|root| {
		let dir = root.join("containers/systemd");
		let job = owned_unit(&dir, "proj-backup.container", "proj");
		let gone = owned_unit(&dir, "proj-old.container", "proj");
		let sc = FakeCtl::new();
		install_quadlet(
			&sc,
			&parse_str(WITH_JOB).unwrap(),
			"proj",
			Path::new(BASE),
			false,
			false,
		)
		.unwrap();
		assert!(job.exists(), "the unit of a scheduled job was removed");
		let calls = sc.log();
		assert!(
			!calls.iter().any(|c| c == &["stop", "proj-backup.service"]),
			"the unit of a scheduled job was stopped: {calls:?}"
		);
		// A service the file no longer has is still retired, as before.
		assert!(
			!gone.exists(),
			"the unit of a removed service is still there"
		);
		assert!(
			calls.iter().any(|c| c == &["stop", "proj-old.service"]),
			"{calls:?}"
		);
	});
}

#[test]
fn a_job_whose_schedule_was_removed_has_its_units_retired() {
	with_env(|root| {
		let dir = root.join("containers/systemd");
		let job = owned_unit(&dir, "proj-backup.container", "proj");
		let sc = FakeCtl::new();
		install_quadlet(
			&sc,
			&parse_str(MANUAL_JOB).unwrap(),
			"proj",
			Path::new(BASE),
			false,
			false,
		)
		.unwrap();
		assert!(
			!job.exists(),
			"the unit of an unscheduled job is still there"
		);
		let calls = sc.log();
		assert!(
			calls.iter().any(|c| c == &["stop", "proj-backup.service"]),
			"{calls:?}"
		);
	});
}

/// A scheduled job that builds its image and has an environment: its export writes a
/// build unit and an env file beside its container.
const BUILT_JOB: &str = "services:\n  web:\n    image: nginx\njobs:\n  backup:\n    build: .\n    environment:\n      MODE: x\n    triggers:\n      schedule: ['0 3 * * *']\n";

#[test]
fn a_reinstall_keeps_the_build_and_env_units_of_a_scheduled_job() {
	with_env(|root| {
		let dir = root.join("containers/systemd");
		let container = owned_unit(&dir, "proj-backup.container", "proj");
		let build = owned_unit(&dir, "proj-backup.build", "proj");
		let env = owned_unit(&dir, "proj-backup.podup.env", "proj");
		let sc = FakeCtl::new();
		install_quadlet(
			&sc,
			&parse_str(BUILT_JOB).unwrap(),
			"proj",
			Path::new(BASE),
			false,
			false,
		)
		.unwrap();
		for path in [&container, &build, &env] {
			assert!(
				path.exists(),
				"{} was removed by the reinstall",
				path.display()
			);
		}
	});
}
