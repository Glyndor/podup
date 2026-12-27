//! CLI-surface checks for `podup autostart install`: what the generated unit
//! carries, and which services it covers.
//!
//! Every scenario runs with `--dry-run`, so nothing is installed and no unit
//! is written; the checks read the unit the command prints. The config home
//! and the runtime directory point at temp dirs, so the real HOME is never
//! touched, and the fake `podman` on `PATH` is a file the command only looks
//! up: it is never run.
//!
//! `autostart` writes systemd units, so these checks run on unix only.

#![cfg(target_os = "linux")]

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

/// A compose file with one plain service and one behind the `debug` profile.
const PROFILED: &str =
	"services:\n  web:\n    image: nginx\n  debug:\n    image: nginx\n    profiles: [debug]\n";

/// A compose file with a single service.
const PLAIN: &str = "services:\n  web:\n    image: nginx\n";

/// A temp workspace holding `compose.yml`, and the temp home the command must
/// use instead of the real one.
struct Workspace {
	dir: tempfile::TempDir,
	home: tempfile::TempDir,
	/// An empty folder used as `PATH`: it holds no `systemctl`.
	bin: tempfile::TempDir,
}

impl Workspace {
	fn new(compose: &str) -> Self {
		let dir = tempfile::tempdir().expect("tempdir");
		fs::write(dir.path().join("compose.yml"), compose).expect("write compose");
		Self {
			dir,
			home: tempfile::tempdir().expect("tempdir"),
			bin: tempfile::tempdir().expect("tempdir"),
		}
	}

	/// Run `podup autostart install --dry-run` with the given extra
	/// arguments, inside the workspace, with the temp home and a `PATH` that
	/// has no `systemctl`.
	fn install(&self, extra: &[&str]) -> Output {
		self.run(extra, true)
	}

	/// Run `podup autostart install`, with `--dry-run` when asked, with the
	/// given extra arguments, inside the workspace, with the temp home and a
	/// `PATH` that has no `systemctl`.
	fn run(&self, extra: &[&str], dry_run: bool) -> Output {
		let mut args = vec!["-f", "compose.yml", "-p", "proj", "autostart", "install"];
		if dry_run {
			args.push("--dry-run");
		}
		let mut cmd = Command::new(env!("CARGO_BIN_EXE_podup"));
		cmd.current_dir(self.dir.path())
			.env("XDG_CONFIG_HOME", self.home.path())
			.env("XDG_RUNTIME_DIR", self.home.path())
			.env("PATH", self.bin.path())
			.env_remove("PODMAN_SOCKET")
			.env_remove("DOCKER_HOST")
			.env_remove("COMPOSE_PROFILES")
			.args(args);
		cmd.args(extra);
		cmd.output().expect("run podup")
	}
}

/// Every file under `dir`, found recursively.
fn files_under(dir: &Path) -> Vec<std::path::PathBuf> {
	let mut found = Vec::new();
	if let Ok(entries) = fs::read_dir(dir) {
		for entry in entries.flatten() {
			let path = entry.path();
			if path.is_dir() {
				found.extend(files_under(&path));
			} else {
				found.push(path);
			}
		}
	}
	found
}

/// A `podman` on `PATH` for the start mode, which needs its absolute path and
/// never runs it.
fn fake_podman() -> tempfile::TempDir {
	let dir = tempfile::tempdir().expect("tempdir");
	let path = dir.path().join("podman");
	fs::write(&path, "#!/bin/sh\nexit 0\n").expect("write podman");
	#[cfg(unix)]
	{
		use std::os::unix::fs::PermissionsExt;
		fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod");
	}
	dir
}

/// The path the command prints, with the temp dir resolved the way the command
/// resolves it.
fn resolved(dir: &Path) -> String {
	std::fs::canonicalize(dir)
		.unwrap_or_else(|_| dir.to_path_buf())
		.display()
		.to_string()
}

/// Without `--dry-run`, a host whose `PATH` has no `systemctl` is refused, and
/// nothing is written under the config home.
#[test]
fn a_real_install_without_systemctl_is_refused_and_writes_nothing() {
	let ws = Workspace::new(PLAIN);
	let out = ws.run(&["--mode", "service"], false);
	let stderr = String::from_utf8_lossy(&out.stderr);
	assert!(!out.status.success(), "the real install must fail");
	assert!(
		stderr.contains("autostart needs systemd"),
		"the refusal must name systemd; stderr: {stderr}"
	);
	assert!(
		files_under(ws.home.path()).is_empty(),
		"no file may be written under XDG_CONFIG_HOME: {:?}",
		files_under(ws.home.path())
	);
}

/// The unit the service-mode dry run prints.
#[test]
fn the_service_unit_carries_the_selected_socket_and_project_directory() {
	let ws = Workspace::new(PLAIN);
	let socket = "/run/user/1000/podman/podman.sock";
	let out = ws.install(&[
		"--mode",
		"service",
		"--socket",
		socket,
		"--project-directory",
		ws.dir.path().to_str().expect("a path"),
	]);
	let stdout = String::from_utf8_lossy(&out.stdout);
	assert!(
		out.status.success(),
		"the dry run must succeed; stderr: {}",
		String::from_utf8_lossy(&out.stderr)
	);
	assert!(
		stdout.contains(&format!("--socket {socket}")),
		"the selected socket must travel into the unit:\n{stdout}"
	);
	assert!(
		stdout.contains(&format!("--project-directory {}", resolved(ws.dir.path()))),
		"the selected project directory must travel into the unit:\n{stdout}"
	);
}

/// A service behind an inactive profile is not part of the project, so quadlet
/// mode must not write a unit for it.
#[test]
fn the_quadlet_units_cover_only_the_active_services() {
	let ws = Workspace::new(PROFILED);
	let out = ws.install(&["--mode", "quadlet"]);
	let stdout = String::from_utf8_lossy(&out.stdout);
	assert!(
		out.status.success(),
		"the dry run must succeed; stderr: {}",
		String::from_utf8_lossy(&out.stderr)
	);
	assert!(
		stdout.contains("proj-web.container"),
		"the active service must have its unit:\n{stdout}"
	);
	assert!(
		!stdout.contains("proj-debug.container"),
		"the service behind an inactive profile must not have a unit:\n{stdout}"
	);
}

/// Start mode resolves the one container the project has. A project whose
/// other service sits behind an inactive profile still has exactly one active
/// service, and must not be refused for having two.
#[test]
fn the_start_unit_names_the_container_the_active_profiles_select() {
	let ws = Workspace::new(PROFILED);
	let podman = fake_podman();
	let mut cmd = Command::new(env!("CARGO_BIN_EXE_podup"));
	cmd.current_dir(ws.dir.path())
		.env("XDG_CONFIG_HOME", ws.home.path())
		.env("XDG_RUNTIME_DIR", ws.home.path())
		.env("PATH", podman.path())
		.env_remove("PODMAN_SOCKET")
		.env_remove("DOCKER_HOST")
		.env_remove("COMPOSE_PROFILES")
		.args([
			"-f",
			"compose.yml",
			"-p",
			"proj",
			"autostart",
			"install",
			"--mode",
			"start",
			"--dry-run",
		]);
	let out = cmd.output().expect("run podup");
	let stdout = String::from_utf8_lossy(&out.stdout);
	assert!(
		out.status.success(),
		"the dry run must succeed; stderr: {}",
		String::from_utf8_lossy(&out.stderr)
	);
	assert!(
		stdout.contains("proj-web-1"),
		"the unit must name the container of the active service:\n{stdout}"
	);
	assert!(
		!stdout.contains("proj-debug-1"),
		"the unit must not name the container of an inactive service:\n{stdout}"
	);
}
