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

#[path = "../../hostile/support/unit_manager.rs"]
mod unit_manager;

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
			} else if entry.file_type().is_ok_and(|kind| kind.is_file()) {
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

/// A compose file with one service built from source, so quadlet mode writes a
/// `.build` unit as well as the container unit.
const BUILT: &str = "services:\n  web:\n    build: .\n";

/// Write an executable `#!/bin/sh` script with the given body into `dir`.
fn write_script(dir: &Path, name: &str, body: &str) {
	let path = dir.join(name);
	fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("write script");
	#[cfg(unix)]
	{
		use std::os::unix::fs::PermissionsExt;
		fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod");
	}
}

/// A `PATH` folder with a `systemctl` and `loginctl` that append every call to
/// `$CALL_LOG` and succeed, and a `podman` that succeeds. Nothing else runs.
fn fake_host(ws: &Workspace) {
	write_script(
		ws.bin.path(),
		"systemctl",
		"echo \"systemctl $*\" >> \"$CALL_LOG\"\nexit 0",
	);
	write_script(
		ws.bin.path(),
		"loginctl",
		"echo \"loginctl $*\" >> \"$CALL_LOG\"\necho yes",
	);
	write_script(
		ws.bin.path(),
		"podman",
		"echo \"podman $*\" >> \"$CALL_LOG\"\nexit 0",
	);
}

/// Run `podup -f compose.yml -p proj autostart <args>` in the workspace, with
/// the fake host on `PATH` and the call log in the workspace.
fn podup_on_fake_host(ws: &Workspace, args: &[&str]) -> Output {
	Command::new(env!("CARGO_BIN_EXE_podup"))
		.current_dir(ws.dir.path())
		.env("XDG_CONFIG_HOME", ws.home.path())
		.env("XDG_RUNTIME_DIR", ws.home.path())
		.env("PATH", ws.bin.path())
		.env("CALL_LOG", ws.dir.path().join("calls.log"))
		.env_remove("PODMAN_SOCKET")
		.env_remove("DOCKER_HOST")
		.env_remove("COMPOSE_PROFILES")
		.args(["-f", "compose.yml", "-p", "proj", "autostart"])
		.args(args)
		.output()
		.expect("run podup")
}

/// The calls the fake host has logged so far, emptied.
fn take_calls(ws: &Workspace) -> Vec<String> {
	let path = ws.dir.path().join("calls.log");
	let text = fs::read_to_string(&path).unwrap_or_default();
	fs::write(&path, "").expect("clear call log");
	text.lines().map(str::to_string).collect()
}

/// Listens on the Podman socket in the fake runtime dir and reports every
/// connection. A dry run must never reach Podman, so the receiver stays empty.
fn podman_socket_watch(ws: &Workspace) -> std::sync::mpsc::Receiver<()> {
	use std::os::unix::fs::PermissionsExt;
	// The implicit socket lookup trusts a runtime dir only when no group or
	// other can write to it, so the fake one is made private to be reached.
	fs::set_permissions(ws.home.path(), fs::Permissions::from_mode(0o700))
		.expect("make the runtime dir private");
	let dir = ws.home.path().join("podman");
	fs::create_dir_all(&dir).expect("create the socket dir");
	let listener =
		std::os::unix::net::UnixListener::bind(dir.join("podman.sock")).expect("bind the socket");
	let (tx, rx) = std::sync::mpsc::channel();
	std::thread::spawn(move || {
		for stream in listener.incoming() {
			let _ = tx.send(());
			drop(stream);
		}
	});
	rx
}

/// The bytes of every file under `dir`, keyed by path, so a later snapshot can
/// be compared with this one byte for byte.
fn snapshot(dir: &Path) -> std::collections::BTreeMap<std::path::PathBuf, Vec<u8>> {
	files_under(dir)
		.into_iter()
		.map(|path| {
			let bytes = fs::read(&path).expect("read file");
			(path, bytes)
		})
		.collect()
}

/// A workspace with a quadlet install of `BUILT` in place, and the call log
/// cleared, ready for a dry run.
fn installed_quadlet() -> (
	Workspace,
	std::collections::BTreeMap<std::path::PathBuf, Vec<u8>>,
) {
	let ws = Workspace::new(BUILT);
	fake_host(&ws);
	let out = podup_on_fake_host(&ws, &["install", "--mode", "quadlet"]);
	assert!(
		out.status.success(),
		"the real quadlet install must succeed: {}",
		String::from_utf8_lossy(&out.stderr)
	);
	let before = snapshot(ws.home.path());
	assert!(!before.is_empty(), "the install must write unit files");
	take_calls(&ws);
	(ws, before)
}

/// `autostart rebuild --dry-run` prints the units and the restarts it would
/// run, and changes nothing: no state-changing systemctl call, no file touched.
#[test]
fn rebuild_dry_run_changes_nothing() {
	let (ws, before) = installed_quadlet();
	let out = podup_on_fake_host(&ws, &["rebuild", "--dry-run"]);
	let calls = take_calls(&ws);
	let stdout = String::from_utf8_lossy(&out.stdout);
	assert!(out.status.success(), "rebuild --dry-run must succeed");
	assert!(
		stdout.contains("restart proj-web-build.service"),
		"the dry run must print the restart it would run; stdout: {stdout}"
	);
	assert_eq!(unit_manager::state_changes(&calls), Vec::<String>::new());
	assert_eq!(snapshot(ws.home.path()), before, "no unit file may change");
}

/// `autostart uninstall --dry-run` prints what it would stop and remove, and
/// changes nothing.
#[test]
fn uninstall_dry_run_changes_nothing() {
	let (ws, before) = installed_quadlet();
	let out = podup_on_fake_host(&ws, &["uninstall", "--dry-run"]);
	let calls = take_calls(&ws);
	assert!(out.status.success(), "uninstall --dry-run must succeed");
	assert_eq!(unit_manager::state_changes(&calls), Vec::<String>::new());
	assert_eq!(snapshot(ws.home.path()), before, "no unit file may change");
}

/// `autostart uninstall --purge --dry-run` leaves the stack up: it changes no
/// unit, runs no state-changing systemctl call and does not take the containers
/// down.
#[test]
fn uninstall_purge_dry_run_keeps_the_stack_up() {
	let (ws, before) = installed_quadlet();
	let connections = podman_socket_watch(&ws);
	let out = podup_on_fake_host(&ws, &["uninstall", "--purge", "--dry-run"]);
	let calls = take_calls(&ws);
	// The accept thread may report a connection just after the child exits, so
	// the window is waited for; a dry run leaves the receiver empty for all of it.
	assert!(
		connections
			.recv_timeout(std::time::Duration::from_millis(300))
			.is_err(),
		"a dry run must not connect to the Podman socket"
	);
	assert_eq!(unit_manager::state_changes(&calls), Vec::<String>::new());
	assert_eq!(snapshot(ws.home.path()), before, "no unit file may change");
	assert!(
		out.status.success(),
		"uninstall --purge --dry-run must succeed"
	);
}

/// `autostart uninstall --dry-run` in service mode changes no unit file and
/// runs no `disable`, `stop` or `daemon-reload`.
#[test]
fn service_uninstall_dry_run_changes_nothing() {
	let ws = Workspace::new(PLAIN);
	fake_host(&ws);
	let out = podup_on_fake_host(&ws, &["install", "--mode", "service"]);
	assert!(
		out.status.success(),
		"the real service install must succeed: {}",
		String::from_utf8_lossy(&out.stderr)
	);
	let before = snapshot(ws.home.path());
	assert!(!before.is_empty(), "the install must write unit files");
	take_calls(&ws);
	let out = podup_on_fake_host(&ws, &["uninstall", "--dry-run"]);
	let calls = take_calls(&ws);
	assert!(out.status.success(), "uninstall --dry-run must succeed");
	assert_eq!(unit_manager::state_changes(&calls), Vec::<String>::new());
	assert_eq!(snapshot(ws.home.path()), before, "no unit file may change");
}
