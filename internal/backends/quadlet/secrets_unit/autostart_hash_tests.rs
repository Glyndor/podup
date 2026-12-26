//! The `podup.config-hash` label of the units `autostart --mode quadlet` installs:
//! a container that mounts a file this host does not have carries no hash, and one
//! whose inputs are all here carries its own.

use std::path::Path;

use crate::quadlet::generate_for_autostart;

/// `web` mounts a file secret that is not on this host; `api` mounts nothing that
/// needs a file.
const MIXED: &str = "services:\n  web:\n    image: nginx\n    secrets: [filesec]\n  api:\n    image: nginx\nsecrets:\n  filesec:\n    file: ./absent-filesec.txt\n";

/// The text of the container unit `name`, from an export of `MIXED` for autostart.
fn autostart_unit(name: &str) -> String {
	let dir = tempfile::tempdir().unwrap();
	let path = dir.path().join("compose.yaml");
	std::fs::write(&path, MIXED).unwrap();
	let file = crate::compose::parse_files_with_project_in(
		&[path],
		&[],
		true,
		Some(dir.path()),
		Some("proj"),
	)
	.unwrap();
	let out = generate_for_autostart(&file, "proj", Path::new("/srv/app"));
	out.units
		.iter()
		.find(|u| u.filename == name)
		.map(|u| u.contents.clone())
		.unwrap_or_else(|| panic!("no unit {name}"))
}

/// The container that mounts the absent file carries no config hash label, since
/// its hash cannot be computed here.
#[test]
fn an_autostart_container_whose_file_secret_is_absent_carries_no_config_hash() {
	let web = autostart_unit("proj-web.container");
	assert!(!web.contains("Label=podup.config-hash="), "{web}");
}

/// The container that mounts nothing from a file keeps its own config hash label,
/// exactly one, next to the units of the file.
#[test]
fn an_autostart_container_with_no_file_input_keeps_its_config_hash() {
	let api = autostart_unit("proj-api.container");
	let hashes = api
		.lines()
		.filter(|line| line.starts_with("Label=podup.config-hash="))
		.count();
	assert_eq!(hashes, 1, "{api}");
}
