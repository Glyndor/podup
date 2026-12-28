//! Tests for the `autostart` command group: the wiring between the CLI's
//! flags and the units it generates.
//!
//! Split out of the command module to keep it within the source line limit
//! and to follow the repository's rule that a test module under `internal/`
//! lives in a sibling `<stem>_tests.rs` file.

use super::*;

/// The CLI's own values, with the socket the operator selected.
fn env(socket: Option<&str>) -> AutostartEnv<'static> {
	AutostartEnv {
		profile: &[],
		env_files: &[],
		socket: socket.map(str::to_string),
		connection_pool_size: None,
		project_directory: None,
		dry_run: false,
	}
}

/// The CLI's own values, with the project directory the operator selected.
fn env_with_dir(dir: PathBuf) -> AutostartEnv<'static> {
	AutostartEnv {
		profile: &[],
		env_files: &[],
		socket: None,
		connection_pool_size: None,
		project_directory: Some(dir),
		dry_run: false,
	}
}

fn compose_file() -> ComposeFile {
	podup::parse_str("services:\n  web:\n    image: nginx\n").expect("the file parses")
}

#[cfg(unix)]
fn path_with_fake_binaries_first(root: &std::path::Path) -> std::ffi::OsString {
	let mut paths = vec![root.to_path_buf()];
	if let Some(path) = std::env::var_os("PATH") {
		paths.extend(std::env::split_paths(&path));
	}
	std::env::join_paths(paths).expect("the test PATH joins")
}

/// The socket the operator selected must reach the generated unit: the
/// unit runs with no environment of the operator's, so without it the boot
/// path would talk to the default instance instead of the selected one.
#[test]
fn the_selected_socket_reaches_the_service_unit() {
	let dir = tempfile::tempdir().expect("a temp dir");
	let compose = dir.path().join("compose.yml");
	std::fs::write(&compose, "services:\n  web:\n    image: nginx\n").expect("the file");
	let opts = service_unit_opts(
		&env(Some("/run/user/1000/podman/podman.sock")),
		&[compose],
		"app",
		dir.path(),
		&compose_file(),
	)
	.expect("the options build");
	let unit = podup::autostart::render_service_unit(&opts);
	assert!(
		unit.contains("--socket /run/user/1000/podman/podman.sock"),
		"the selected socket must travel into the unit:\n{unit}"
	);
}

/// The same for start mode, whose unit runs `podman` directly.
#[test]
fn the_selected_socket_reaches_the_start_unit() {
	let opts = start_unit_opts(
		&env(Some("/run/user/1000/podman/podman.sock")),
		"app",
		"app-web-1",
		PathBuf::from("/usr/bin/podman"),
		&compose_file(),
	);
	let unit = podup::autostart::render_start_unit(&opts);
	assert!(
		unit.contains("--url unix:///run/user/1000/podman/podman.sock"),
		"the selected socket must travel into the unit:\n{unit}"
	);
}

/// With no socket selected, the unit carries none: the boot path then
/// talks to the default instance, exactly as the operator's own run would.
#[test]
fn no_selected_socket_leaves_the_unit_without_one() {
	let opts = start_unit_opts(
		&env(None),
		"app",
		"app-web-1",
		PathBuf::from("/usr/bin/podman"),
		&compose_file(),
	);
	let unit = podup::autostart::render_start_unit(&opts);
	assert!(!unit.contains("--url"), "{unit}");
}

/// The project directory must reach the unit: podup resolves relative
/// paths against the compose file's own directory, so without the flag
/// the boot path resolves them somewhere else than the operator's own run
/// did.
#[test]
fn the_selected_project_directory_reaches_the_service_unit() {
	let dir = tempfile::tempdir().expect("a temp dir");
	let compose = dir.path().join("compose.yml");
	std::fs::write(&compose, "services:\n  web:\n    image: nginx\n").expect("the file");
	let opts = service_unit_opts(
		&env_with_dir(dir.path().to_path_buf()),
		&[compose],
		"app",
		dir.path(),
		&compose_file(),
	)
	.expect("the options build");
	let unit = podup::autostart::render_service_unit(&opts);
	// The path is written as the platform spells it once resolved (macOS maps
	// `/var` to `/private/var`, Windows writes a quoted verbatim path), so the
	// test looks for the flag and for the directory's own name.
	let name = dir
		.path()
		.file_name()
		.and_then(|n| n.to_str())
		.expect("a temp dir has a name");
	let flag_line = unit
		.lines()
		.find(|l| l.starts_with("ExecStart=") && l.contains("--project-directory"))
		.unwrap_or_else(|| panic!("no ExecStart carries the flag:\n{unit}"));
	assert!(
		flag_line.contains(name),
		"the selected project directory must travel into the unit:\n{unit}"
	);
}

/// Without one selected there is nothing to carry: podup derives the base
/// from the compose file, as it does for the operator's own run.
#[test]
fn no_selected_project_directory_leaves_the_unit_without_one() {
	let dir = tempfile::tempdir().expect("a temp dir");
	let compose = dir.path().join("compose.yml");
	std::fs::write(&compose, "services:\n  web:\n    image: nginx\n").expect("the file");
	let opts = service_unit_opts(&env(None), &[compose], "app", dir.path(), &compose_file())
		.expect("the options build");
	let unit = podup::autostart::render_service_unit(&opts);
	assert!(!unit.contains("--project-directory"), "{unit}");
}

/// A compose file with a service behind an inactive profile.
fn profiled_file() -> ComposeFile {
	podup::parse_str(
		"services:\n  web:\n    image: nginx\n  debug:\n    image: nginx\n    profiles: [debug]\n",
	)
	.expect("the file parses")
}

/// Quadlet mode writes one unit per service, so a service behind an
/// inactive profile would get a unit of its own and start at every boot.
#[test]
fn the_active_profiles_select_the_services_the_quadlet_units_are_built_from() {
	let selected = selected_services(&profiled_file(), &[]);
	let units =
		podup::quadlet::generate_for_autostart(&selected, "proj", std::path::Path::new("/srv/app"));
	let names: Vec<&str> = units.units.iter().map(|u| u.filename.as_str()).collect();
	assert!(
		names.contains(&"proj-web.container"),
		"the service without a profile must have its unit: {names:?}"
	);
	assert!(
		!names.contains(&"proj-debug.container"),
		"the service behind an inactive profile must not have a unit: {names:?}"
	);
}

/// Start mode resolves the one container the project has. A project whose
/// other service sits behind an inactive profile still has exactly one
/// active service, and must not be refused for having two.
#[test]
fn the_active_profiles_select_the_container_the_start_unit_names() {
	let selected = selected_services(&profiled_file(), &[]);
	let container = podup::autostart::sole_container(&selected, "proj")
		.expect("the project has one active service");
	assert_eq!(container, "proj-web-1");
}

/// The Quadlet install refuses a declaration behind an inactive profile before
/// the profile drops it, as `generate quadlet` does. The refusal comes out of
/// the selection, so the install that follows it never runs.
#[test]
fn a_quadlet_install_refuses_a_declaration_behind_an_inactive_profile() {
	let file = podup::parse_str(
		"services:\n  web:\n    image: nginx\n  app:\n    image: nginx\n    profiles: [debug]\n    x-podup-ingress:\n      policy: ./ingress.policy\n      port: 3000\n      publish: \"127.0.0.1:8080\"\n",
	)
	.expect("the file parses");
	let err = quadlet_selected(&file, &[])
		.expect_err("the declaration is refused before the profile drops it")
		.to_string();
	assert!(
		err.contains("service 'app' declares x-podup-ingress"),
		"{err}"
	);
}

#[cfg(target_os = "linux")]
#[test]
fn uninstall_dispatch_recognises_a_lone_owned_pod_and_leaves_foreign_pods() {
	use std::os::unix::fs::PermissionsExt;
	for marker in ["# podup-owner: proj\n", "# podup-owner: other\n", ""] {
		let dir = tempfile::tempdir().unwrap();
		let root = dir.path();
		let units = root.join("containers/systemd");
		std::fs::create_dir_all(&units).unwrap();
		let pod = units.join("proj.pod");
		let body = format!("{marker}[Pod]\nPodName=proj\n");
		std::fs::write(&pod, &body).unwrap();
		let systemctl = root.join("systemctl");
		std::fs::write(
			&systemctl,
			"#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"$XDG_CONFIG_HOME/calls\"\ncase \"$*\" in *--property=ActiveState,Result*) printf 'ActiveState=inactive\\nResult=success\\n';; *--property=Result*) echo success;; esac\n",
		)
		.unwrap();
		std::fs::set_permissions(&systemctl, std::fs::Permissions::from_mode(0o700)).unwrap();
		let path = path_with_fake_binaries_first(root);
		temp_env::with_vars(
			[
				("XDG_CONFIG_HOME", Some(root.as_os_str())),
				("PATH", Some(path.as_os_str())),
			],
			|| {
				let runtime = tokio::runtime::Builder::new_current_thread()
					.enable_all()
					.build()
					.unwrap();
				runtime
					.block_on(dispatch(
						&env(None),
						&[],
						"proj".to_string(),
						root.to_path_buf(),
						&compose_file(),
						&AutostartCommands::Uninstall { purge: false },
					))
					.unwrap();
			},
		);
		let calls = std::fs::read_to_string(root.join("calls")).unwrap();
		if marker == "# podup-owner: proj\n" {
			assert!(
				!pod.exists(),
				"the Quadlet uninstaller must remove the lone pod unit"
			);
			assert!(calls.contains("--user stop proj-pod.service\n"), "{calls}");
			assert!(!calls.contains("disable"), "{calls}");
		} else {
			assert_eq!(std::fs::read_to_string(&pod).unwrap(), body);
			assert!(!calls.contains("stop proj-pod.service"), "{calls}");
		}
	}
}

#[cfg(unix)]
#[test]
fn uninstall_dispatch_propagates_detection_failure_without_touching_services() {
	use std::os::unix::fs::PermissionsExt;
	for purge in [false, true] {
		let dir = tempfile::tempdir().unwrap();
		let root = dir.path();
		let units = root.join("containers/systemd");
		std::fs::create_dir_all(&units).unwrap();
		let pod = units.join("proj.pod");
		let body = "# podup-owner: proj\n[Pod]\nPodName=proj\n";
		std::fs::write(&pod, body).unwrap();
		let fifo = units.join("proj-bad.build");
		// Named by its path because the fake `PATH` puts its own binaries first.
		assert!(std::process::Command::new("/usr/bin/mkfifo")
			.arg(&fifo)
			.status()
			.unwrap()
			.success());
		let ctl = root.join("systemctl");
		std::fs::write(
			&ctl,
			"#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"$XDG_CONFIG_HOME/calls\"\n",
		)
		.unwrap();
		std::fs::set_permissions(&ctl, std::fs::Permissions::from_mode(0o700)).unwrap();
		let path = path_with_fake_binaries_first(root);
		temp_env::with_vars(
			[
				("XDG_CONFIG_HOME", Some(root.as_os_str())),
				("PATH", Some(path.as_os_str())),
			],
			|| {
				let runtime = tokio::runtime::Builder::new_current_thread()
					.enable_all()
					.build()
					.unwrap();
				let error = runtime
					.block_on(dispatch(
						&env(None),
						&[],
						"proj".to_string(),
						root.to_path_buf(),
						&compose_file(),
						&AutostartCommands::Uninstall { purge },
					))
					.unwrap_err();
				assert!(error.to_string().contains("proj-bad.build"), "{error}");
			},
		);
		assert!(
			!root.join("calls").exists(),
			"neither uninstaller should run"
		);
		assert_eq!(std::fs::read_to_string(&pod).unwrap(), body);
		assert!(std::fs::symlink_metadata(fifo).is_ok());
	}
}
