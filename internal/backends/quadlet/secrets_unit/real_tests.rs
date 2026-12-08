//! The unit against the real tools: `systemd-analyze`, the Quadlet generator,
//! Podman, and a live systemd user manager. Each test skips by name, with a
//! `SKIP:` line, where its tool is missing.

use super::tests::{generate, secrets_unit, yaml_path, BASE, FILE_SECRET};
use crate::backends::quadlet::tests::generator::generator;
use crate::backends::quadlet::tests::real_env::{command, manager_unit_dir};
use crate::compose::parse_str;
use crate::quadlet::generate_at;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::Path;
use std::process::{Command, Output, Stdio};

/// The words of an `ExecStart=` line the way systemd reads it for the
/// shape written here: double-quoted words, `\\` and `\"` escapes, `%%` and
/// `$$` for the literal characters.
pub(super) fn words(line: &str) -> Vec<String> {
	let mut out = Vec::new();
	let mut chars = line.chars().peekable();
	while let Some(&c) = chars.peek() {
		if c == ' ' {
			chars.next();
		} else if c == '"' {
			chars.next();
			let mut word = String::new();
			while let Some(c) = chars.next() {
				match c {
					'"' => break,
					'\\' => word.push(chars.next().unwrap()),
					'%' | '$' => {
						assert_eq!(chars.next(), Some(c), "a lone in");
						word.push(c);
					}
					other => word.push(other),
				}
			}
			out.push(word);
		} else {
			let mut word = String::new();
			while let Some(&c) = chars.peek() {
				if c == ' ' {
					break;
				}
				word.push(c);
				chars.next();
			}
			out.push(word);
		}
	}
	out
}

pub(super) fn exec_lines(unit: &str) -> Vec<Vec<String>> {
	unit.lines()
		.filter_map(|l| l.strip_prefix("ExecStart="))
		.map(words)
		.collect()
}

/// Whether the tests that run `podman` may. They need the Podman the export is
/// written for (the floor): the 4.9 of the `ubuntu-latest` runner reads `podman
/// secret create` differently (it refuses a regular file on standard input, and
/// `--replace` fails for a secret that does not exist), so a test that ran it
/// would fail for a reason that is no fault of the code. The Quadlet generator
/// helper judges the version, skips with a line on stderr, and fails instead
/// where `PODUP_REQUIRE_QUADLET_GENERATOR=1` says a Podman at the floor is
/// guaranteed.
pub(super) fn podman_available() -> bool {
	crate::backends::quadlet::tests::generator::generator().is_some()
		&& command("podman").arg("--version").output().is_ok()
}

#[test]
fn systemd_accepts_the_unit() {
	let dir = tempfile::tempdir().unwrap();
	let out = generate(&FILE_SECRET.replace("./token.txt", "/srv/my dir/%h/$$HOME/t.txt"));
	let unit = secrets_unit(&out).unwrap();
	let path = dir.path().join("proj-podup-secrets.service");
	std::fs::write(&path, unit).unwrap();
	let Ok(run) = command("systemd-analyze")
		.args(["--user", "verify"])
		.arg(&path)
		.output()
	else {
		eprintln!("SKIP: systemd-analyze is not installed");
		return;
	};
	let text = String::from_utf8_lossy(&run.stderr);
	// A unit is judged by what is said about this file.
	assert!(
		!text.contains("proj-podup-secrets.service:"),
		"systemd-analyze complained"
	);
}

#[test]
fn the_generator_makes_the_container_wait_for_the_unit() {
	let Some(generator) = generator() else {
		return;
	};
	let dir = tempfile::tempdir().unwrap();
	let out = generate(FILE_SECRET);
	crate::quadlet::write_units(dir.path(), &out.units).unwrap();
	let run = command(&generator)
		.args(["-dryrun", "-user"])
		.env("QUADLET_UNIT_DIRS", dir.path())
		.output()
		.unwrap();
	let text = String::from_utf8_lossy(&run.stdout).into_owned();
	assert!(
		text.contains("Requires=proj-podup-secrets.service")
			&& text.contains("After=proj-podup-secrets.service")
	);
	assert!(text.contains("--secret proj_secret_token"));
}

/// The unit's own commands, run: the secret is made from the file, a
/// container reads it, a file that is gone makes the command fail, and a
/// container whose secret does not exist does not start.
#[test]
fn the_unit_creates_the_secret_and_a_missing_file_fails_closed() {
	if !podman_available() {
		eprintln!("SKIP: podman is not installed");
		return;
	}
	let dir = tempfile::tempdir().unwrap();
	let file = dir.path().join("token.txt");
	std::fs::write(&file, "from-the-file").unwrap();
	let project = format!("t{}secrets", std::process::id());
	let yaml = FILE_SECRET.replace("./token.txt", file.to_str().unwrap());
	let out = generate_at(&parse_str(&yaml).unwrap(), &project, Path::new(BASE));
	let unit = out
		.units
		.iter()
		.find(|u| u.filename.ends_with("podup-secrets.service"))
		.unwrap();
	let scoped = format!("{project}_secret_token");
	let create = || {
		let lines = exec_lines(&unit.contents);
		assert_eq!(lines.len(), 1);
		let mut args = lines[0].iter();
		command(args.next().unwrap()).args(args).output().unwrap()
	};
	let cleanup = || {
		let _ = command("podman").args(["secret", "rm", &scoped]).output();
	};
	cleanup();
	let made = create();
	assert!(made.status.success());
	let read = command("podman")
		.args([
			"run",
			"--rm",
			"--secret",
			&scoped,
			"docker.io/library/busybox:latest",
			"cat",
		])
		.arg(format!("/run/secrets/{scoped}"))
		.output()
		.unwrap();
	assert_eq!(String::from_utf8_lossy(&read.stdout), "from-the-file");
	// The file is rotated: the next start of the unit makes the secret again
	// from the new bytes (`--replace`), and does not fail on the old one.
	std::fs::write(&file, "rotated").unwrap();
	let again = create();
	assert!(again.status.success());
	let reread = command("podman")
		.args([
			"run",
			"--rm",
			"--secret",
			&scoped,
			"docker.io/library/busybox:latest",
			"cat",
		])
		.arg(format!("/run/secrets/{scoped}"))
		.output()
		.unwrap();
	assert_eq!(String::from_utf8_lossy(&reread.stdout), "rotated");
	let labelled = command("podman")
		.args([
			"secret",
			"inspect",
			"--format",
			"{{index .Spec.Labels \"podup.project\"}}",
			&scoped,
		])
		.output()
		.unwrap();
	assert_eq!(String::from_utf8_lossy(&labelled.stdout).trim(), project);

	// The file goes away: the unit's command fails, so the containers that
	// require it are not started.
	std::fs::remove_file(&file).unwrap();
	let again = create();
	assert!(
		!again.status.success(),
		"the command succeeded with no file"
	);
	cleanup();
	// And a container that names a secret that does not exist does not start.
	let missing = command("podman")
		.args([
			"run",
			"--rm",
			"--secret",
			&scoped,
			"docker.io/library/busybox:latest",
			"true",
		])
		.output()
		.unwrap();
	assert!(!missing.status.success());
}

// --- a live systemd user manager --------------------------------------

/// What `cmd` said within `secs`, or why it did not: it did not start, or it
/// was killed at the limit. Nothing is raised, so a caller can record the
/// failure and keep the result it already has.
fn bounded(mut cmd: Command, secs: u64) -> Result<Output, String> {
	cmd.stdin(Stdio::null())
		.stdout(Stdio::piped())
		.stderr(Stdio::piped());
	let program = cmd.get_program().to_string_lossy().into_owned();
	let mut child = cmd
		.spawn()
		.map_err(|e| format!("{program} did not start: {e}"))?;
	let started = std::time::Instant::now();
	loop {
		if child
			.try_wait()
			.map_err(|e| format!("{program}: {e}"))?
			.is_some()
		{
			return child
				.wait_with_output()
				.map_err(|e| format!("{program}: {e}"));
		}
		if started.elapsed().as_secs() > secs {
			let _ = child.kill();
			let _ = child.wait();
			return Err(format!("{program} did not end in {secs} s"));
		}
		std::thread::sleep(std::time::Duration::from_millis(50));
	}
}

fn limited(program: &str, args: &[&str], secs: u64) -> Output {
	let mut cmd = command(program);
	cmd.args(args);
	bounded(cmd, secs).unwrap_or_else(|e| panic!("{e}"))
}

/// Whether the native lane requires a live user manager. There a skip would
/// hide the only test of the unit against systemd, so it is a failure.
fn required_by_env() -> bool {
	std::env::var_os("PODUP_REQUIRE_USER_MANAGER").is_some_and(|v| v == "1")
}

/// The uid of the runtime directory that `command()` gives every program. It is
/// read from a child's environment, never from `USER` or this process's
/// `XDG_RUNTIME_DIR`, which other tests change while they run.
fn pinned_uid() -> Option<u32> {
	let out = command("sh")
		.args(["-c", "printf %s \"$XDG_RUNTIME_DIR\""])
		.output()
		.ok()?;
	let dir = String::from_utf8(out.stdout).ok()?;
	Path::new(&dir).file_name()?.to_str()?.parse().ok()
}

/// One line of metadata for a socket, under the fixed name `name`: device,
/// inode, whether its owner is the runtime user, and file type. The path and
/// the owner number are not written.
fn entry_line(name: &str, path: &Path, runtime_uid: Option<u32>) -> String {
	match std::fs::symlink_metadata(path) {
		Ok(m) => {
			let ft = m.file_type();
			let kind = if ft.is_socket() {
				"socket"
			} else if ft.is_symlink() {
				"symlink"
			} else if ft.is_dir() {
				"dir"
			} else {
				"other"
			};
			let owner_is_runtime_user = runtime_uid == Some(m.uid());
			format!(
				"{name}: dev={} ino={} owner_is_runtime_user={owner_is_runtime_user} type={kind}",
				m.dev(),
				m.ino(),
			)
		}
		Err(e) => format!("{name}: {e}"),
	}
}

/// Writes one diagnostic result to stderr. A failure or a timeout is written
/// as it is and does not stop the test.
fn report(label: &str, result: Result<Output, String>) {
	match result {
		Ok(out) => eprintln!(
			"DIAG {label}: {} stdout={:?} stderr={:?}",
			out.status,
			text(&out),
			String::from_utf8_lossy(&out.stderr).trim()
		),
		Err(e) => eprintln!("DIAG {label}: {e}"),
	}
}

/// What the user manager is, as it is now, under `phase`: its version and
/// state, the manager unit's lifecycle, the bus name's owner, and the sockets
/// the client uses. Each command has five seconds.
fn diagnose(phase: &str) {
	let now = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.map_or(0, |d| d.as_secs());
	eprintln!("DIAG {now} {phase}");
	let bounded_cmd = |program: &str, args: &[&str]| {
		let mut cmd = command(program);
		cmd.args(args);
		bounded(cmd, 5)
	};
	report(
		"systemctl --user show",
		bounded_cmd(
			"systemctl",
			&["--user", "show", "-p", "Version", "-p", "SystemState"],
		),
	);
	let uid = pinned_uid();
	match uid {
		Some(uid) => {
			let unit = format!("user@{uid}.service");
			report(
				"systemctl show user@<uid>.service",
				bounded_cmd(
					"systemctl",
					&[
						"show",
						&unit,
						"-p",
						"MainPID",
						"-p",
						"InvocationID",
						"-p",
						"NRestarts",
						"-p",
						"ActiveState",
						"-p",
						"SubState",
						"-p",
						"ExecMainStartTimestampMonotonic",
					],
				),
			);
		}
		None => eprintln!("DIAG uid: not read from the pinned runtime directory"),
	}
	report(
		"busctl --user status org.freedesktop.systemd1",
		bounded_cmd("busctl", &["--user", "status", "org.freedesktop.systemd1"]),
	);
	if let Some(uid) = uid {
		for (name, path) in [
			("bus", format!("/run/user/{uid}/bus")),
			(
				"systemd/private",
				format!("/run/user/{uid}/systemd/private"),
			),
		] {
			eprintln!("DIAG {}", entry_line(name, Path::new(&path), Some(uid)));
		}
	}
}

fn systemctl(args: &[&str]) -> Output {
	let mut all = vec!["--user"];
	all.extend_from_slice(args);
	limited("systemctl", &all, 90)
}

fn text(out: &Output) -> String {
	String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// How a program ended and what it said about it, for a failure message.
fn said(out: &Output) -> String {
	format!(
		"{}: {}",
		out.status,
		String::from_utf8_lossy(&out.stderr).trim()
	)
}

/// Everything the live test puts on this machine, taken off again when it
/// ends, however it ends: the links in the user unit directory, the services,
/// the container and the secret.
struct Live {
	units: Vec<String>,
	container: String,
	secret: String,
}

impl Drop for Live {
	fn drop(&mut self) {
		for unit in self.units.iter().rev() {
			let _ = systemctl(&["stop", unit]);
		}
		let _ = limited("podman", &["rm", "-f", "-t", "0", &self.container], 60);
		let _ = limited("podman", &["secret", "rm", &self.secret], 60);
		// `systemctl link` put a symlink in the user unit directory, named as
		// the unit. It is found by name, not by asking systemd: the file it
		// points at may be gone by now, and then systemd no longer knows it.
		let linked_in = manager_unit_dir();
		for unit in &self.units {
			if let Some(dir) = &linked_in {
				let path = dir.join(unit);
				if std::fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink()) {
					let _ = std::fs::remove_file(&path);
				}
			}
			let _ = systemctl(&["reset-failed", unit]);
		}
		let _ = systemctl(&["daemon-reload"]);
	}
}

/// With a systemd user manager and the Quadlet generator: install what the
/// export wrote, start the container with no secret file and see it stay
/// down with the secrets unit failed, then with the file and see it run with
/// the secret. The file sits under a directory whose name holds `%h` and
/// `$HOME`, so the same run shows that Podman receives the path as written.
#[test]
fn a_live_manager_keeps_the_container_down_until_the_file_exists() {
	let required = required_by_env();
	let Some(generator) = generator() else {
		assert!(
			!required,
			"PODUP_REQUIRE_USER_MANAGER=1 but the Quadlet generator is not available"
		);
		return;
	};
	if !podman_available() {
		assert!(
			!required,
			"PODUP_REQUIRE_USER_MANAGER=1 but podman is not available"
		);
		eprintln!("SKIP: a_live_manager_keeps_the_container_down_until_the_file_exists: podman is not installed");
		return;
	}
	let probe = command("systemctl")
		.args(["--user", "show", "-p", "Version", "--value"])
		.output();
	let alive = probe
		.as_ref()
		.is_ok_and(|o| o.status.success() && !o.stdout.is_empty());
	if !alive {
		let detail = match &probe {
			Ok(out) => said(out),
			Err(e) => e.to_string(),
		};
		assert!(
			!required,
			"PODUP_REQUIRE_USER_MANAGER=1 but systemctl --user does not answer: {detail}"
		);
		eprintln!("SKIP: a_live_manager_keeps_the_container_down_until_the_file_exists: `systemctl --user` does not answer");
		return;
	}
	diagnose("after-probe");
	let project = format!("t{}sec", std::process::id());
	let scoped = format!("{project}_secret_token");
	let web = format!("{project}-web.service");
	let secrets = format!("{project}-podup-secrets.service");
	let mut live = Live {
		units: Vec::new(),
		container: format!("{project}-web"),
		secret: scoped.clone(),
	};

	let dir = tempfile::tempdir().unwrap();
	let secret_dir = dir.path().join("50%h").join("$HOME");
	std::fs::create_dir_all(&secret_dir).unwrap();
	let file = secret_dir.join("token");
	let yaml = format!(
		"services:\n  web:\n    image: docker.io/library/busybox:latest\n    command: [sleep, '120']\n    secrets: [token]\nsecrets:\n  token:\n    file: {}\n",
		yaml_path(file.to_str().unwrap())
	);
	let out = generate_at(&parse_str(&yaml).unwrap(), &project, Path::new(BASE));
	let inputs = dir.path().join("units");
	let generated = dir.path().join("services");
	std::fs::create_dir_all(&generated).unwrap();
	crate::quadlet::write_units(&inputs, &out.units).unwrap();
	let _ = command(&generator)
		.args(["-user"])
		.arg(&generated)
		.env("QUADLET_UNIT_DIRS", &inputs)
		.output()
		.unwrap();
	assert!(generated.join(&web).exists());

	for (index, path) in [generated.join(&web), inputs.join(&secrets)]
		.into_iter()
		.enumerate()
	{
		let unit = path.file_name().unwrap().to_string_lossy().into_owned();
		let phase = if index == 0 { "web" } else { "second" };
		diagnose(&format!("before-link {phase}"));
		// Each link runs once, with systemd's own debug log on stderr.
		let mut link = command("systemctl");
		link.args(["--user", "link", path.to_str().unwrap()])
			.env("SYSTEMD_LOG_LEVEL", "debug")
			.env("SYSTEMD_LOG_TARGET", "console")
			.env("SYSTEMD_COLORS", "0");
		let linked = bounded(link, 90);
		let ok = linked.as_ref().is_ok_and(|out| out.status.success());
		if !ok {
			// Taken before the assertion unwinds and `Live::drop` stops things.
			diagnose(&format!("after-link-failure {phase}"));
		}
		let detail = match &linked {
			Ok(out) => said(out),
			Err(e) => e.clone(),
		};
		assert!(ok, "systemctl --user link {}: {detail}", path.display());
		live.units.push(unit);
	}
	let reloaded = systemctl(&["daemon-reload"]);
	assert!(
		reloaded.status.success(),
		"systemctl --user daemon-reload: {}",
		said(&reloaded)
	);

	// No file: the secrets unit fails and the container does not start.
	let started = systemctl(&["start", &web]);
	assert!(
		!started.status.success(),
		"the container started with no secret file"
	);
	let state = systemctl(&["show", "-p", "ActiveState", "--value", &secrets]);
	assert_eq!(text(&state), "failed", "show: {}", said(&state));
	let active = systemctl(&["is-active", &web]);
	assert_ne!(text(&active), "active", "is-active: {}", said(&active));

	// The file exists: the secrets unit runs, the container starts, and the
	// secret holds the bytes of the file at the path as it was written.
	std::fs::write(&file, "live-secret").unwrap();
	let _ = systemctl(&["reset-failed", &secrets]);
	let started = systemctl(&["start", &web]);
	assert!(
		started.status.success(),
		"systemctl --user start: {}",
		said(&started)
	);
	let active = systemctl(&["is-active", &web]);
	assert_eq!(text(&active), "active", "is-active: {}", said(&active));
	let state = systemctl(&["show", "-p", "ActiveState", "--value", &secrets]);
	assert_eq!(text(&state), "active", "show: {}", said(&state));
	let read = limited(
		"podman",
		// The compose name, not the Podman name: where `up` mounts it.
		&["exec", &live.container, "cat", "/run/secrets/token"],
		60,
	);
	// The message holds neither what the container printed nor the secret.
	assert!(
		text(&read) == "live-secret",
		"podman exec did not show the bytes of the file: {}",
		read.status
	);
}
