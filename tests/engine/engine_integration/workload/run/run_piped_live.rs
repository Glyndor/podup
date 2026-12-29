//! Live `podup run -i` without a terminal, against real Podman: the caller's
//! input reaches the command, the command sees its end, and the exit code, the
//! two output channels and the `--rm` clean-up follow the run's end.
use super::*;
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const IMAGE: &str = "alpine:latest";
const DEADLINE: Duration = Duration::from_secs(120);

/// What one `podup` run left behind.
struct Ran {
	status: i32,
	stdout: Vec<u8>,
	stderr: Vec<u8>,
	elapsed: Duration,
}

/// A deterministic payload of `len` bytes, with newlines in it, so a line
/// reader has something to stop at.
fn payload(len: usize) -> Vec<u8> {
	let mut state: u32 = 0x9e37_79b9;
	(0..len)
		.map(|_| {
			state ^= state << 13;
			state ^= state >> 17;
			state ^= state << 5;
			(state & 0xff) as u8
		})
		.collect()
}

/// The project of one test: a single `app` service, taken down with
/// `down -v` when the test ends, however it ends. The run's default network
/// is `<project>_default`, which `run --rm` does not remove.
fn piped_guard(tag: &str) -> DownGuard {
	DownGuard::new(tag, &format!("services:\n  app:\n    image: {IMAGE}\n"))
}

/// Run `podup -f <compose> -p <project> <args>` with `input` on its standard
/// input, or with no input at all when `input` is `None`.
fn run_podup(down: &DownGuard, args: &[&str], input: Option<Vec<u8>>) -> Ran {
	let mut child = Command::new(env!("CARGO_BIN_EXE_podup"))
		.args(["-f", down.compose_path(), "-p", down.name()])
		.args(args)
		.current_dir(down.dir())
		.stdin(if input.is_some() {
			Stdio::piped()
		} else {
			Stdio::null()
		})
		.stdout(Stdio::piped())
		.stderr(Stdio::piped())
		.spawn()
		.expect("spawn podup");
	let started = Instant::now();
	let writer = child.stdin.take().map(|mut stdin| {
		let data = input.unwrap_or_default();
		std::thread::spawn(move || {
			// A command that stops reading early closes the pipe: that is not
			// an error of this test.
			let _ = stdin.write_all(&data);
		})
	});
	let mut out = child.stdout.take().expect("piped stdout");
	let out_reader = std::thread::spawn(move || {
		let mut bytes = Vec::new();
		let _ = out.read_to_end(&mut bytes);
		bytes
	});
	let mut err = child.stderr.take().expect("piped stderr");
	let err_reader = std::thread::spawn(move || {
		let mut bytes = Vec::new();
		let _ = err.read_to_end(&mut bytes);
		bytes
	});
	let status = loop {
		if let Some(status) = child.try_wait().expect("poll podup") {
			break status.code().unwrap_or(-1);
		}
		if started.elapsed() > DEADLINE {
			let _ = child.kill();
			let _ = child.wait();
			panic!("podup did not finish within {DEADLINE:?}");
		}
		std::thread::sleep(Duration::from_millis(20));
	};
	let elapsed = started.elapsed();
	if let Some(writer) = writer {
		let _ = writer.join();
	}
	Ran {
		status,
		stdout: out_reader.join().expect("stdout reader"),
		stderr: err_reader.join().expect("stderr reader"),
		elapsed,
	}
}

/// The containers of this project that are still there, by id.
fn containers_left(project: &str) -> String {
	let out = Command::new("podman")
		.args(["ps", "-a", "-q", "--filter", &format!("name={project}")])
		.output()
		.expect("list containers");
	String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// Remove what a test left behind, so one failure does not leak into the next.
fn remove_left(project: &str) {
	let ids = containers_left(project);
	if !ids.is_empty() {
		let mut args = vec!["rm", "-f"];
		args.extend(ids.split_whitespace());
		let _ = Command::new("podman").args(args).output();
	}
}

#[tokio::test]
async fn zero_bytes_of_input_end_the_command_with_no_output() {
	let _client = match podman().await {
		Some(d) => d,
		None => return,
	};
	let down = piped_guard("pipe-zero");
	let project = down.name().to_string();

	let ran = run_podup(
		&down,
		&["run", "--rm", "-i", "-T", "app", "wc", "-c"],
		Some(Vec::new()),
	);

	assert_eq!(
		ran.status,
		0,
		"stderr: {}",
		String::from_utf8_lossy(&ran.stderr)
	);
	assert_eq!(String::from_utf8_lossy(&ran.stdout).trim(), "0");
	assert_eq!(containers_left(&project), "", "--rm left a container");
}

#[tokio::test]
async fn one_line_of_input_reaches_the_command() {
	let _client = match podman().await {
		Some(d) => d,
		None => return,
	};
	let down = piped_guard("pipe-line");
	let project = down.name().to_string();

	let ran = run_podup(
		&down,
		&["run", "--rm", "-i", "-T", "app", "cat"],
		Some(b"hello\n".to_vec()),
	);

	assert_eq!(
		ran.status,
		0,
		"stderr: {}",
		String::from_utf8_lossy(&ran.stderr)
	);
	assert_eq!(ran.stdout, b"hello\n");
	assert_eq!(containers_left(&project), "", "--rm left a container");
}

#[tokio::test]
async fn five_megabytes_of_input_come_back_unchanged() {
	let _client = match podman().await {
		Some(d) => d,
		None => return,
	};
	let down = piped_guard("pipe-five");
	let project = down.name().to_string();
	let input = payload(5 * 1024 * 1024);

	let ran = run_podup(
		&down,
		&["run", "--rm", "-i", "-T", "app", "cat"],
		Some(input.clone()),
	);

	assert_eq!(
		ran.status,
		0,
		"stderr: {}",
		String::from_utf8_lossy(&ran.stderr)
	);
	assert!(
		ran.stdout == input,
		"the output differs from the input: {} bytes against {}",
		ran.stdout.len(),
		input.len()
	);
	assert_eq!(containers_left(&project), "", "--rm left a container");
}

#[tokio::test]
async fn head_of_five_megabytes_ends_at_once() {
	let _client = match podman().await {
		Some(d) => d,
		None => return,
	};
	let down = piped_guard("pipe-head");
	let project = down.name().to_string();
	let input = payload(5 * 1024 * 1024);
	let first_line = input[..=input.iter().position(|b| *b == b'\n').unwrap()].to_vec();

	let ran = run_podup(
		&down,
		&["run", "--rm", "-i", "-T", "app", "head", "-1"],
		Some(input),
	);

	assert_eq!(
		ran.status,
		0,
		"stderr: {}",
		String::from_utf8_lossy(&ran.stderr)
	);
	assert!(ran.stdout == first_line, "the first line did not come back");
	assert!(
		ran.elapsed < Duration::from_secs(20),
		"head -1 took {:?}; the run must not wait for the whole input",
		ran.elapsed
	);
	assert_eq!(containers_left(&project), "", "--rm left a container");
}

#[tokio::test]
async fn the_exit_code_of_the_command_is_the_status_of_podup() {
	let _client = match podman().await {
		Some(d) => d,
		None => return,
	};
	let down = piped_guard("pipe-exit");
	let project = down.name().to_string();

	let ran = run_podup(
		&down,
		&[
			"run",
			"--rm",
			"-i",
			"-T",
			"app",
			"sh",
			"-c",
			"cat >/dev/null; exit 7",
		],
		Some(b"x\n".to_vec()),
	);

	assert_eq!(
		ran.status,
		7,
		"stderr: {}",
		String::from_utf8_lossy(&ran.stderr)
	);
	assert_eq!(containers_left(&project), "", "--rm left a container");
}

#[tokio::test]
async fn stdout_and_stderr_arrive_on_their_own_channels() {
	let _client = match podman().await {
		Some(d) => d,
		None => return,
	};
	let down = piped_guard("pipe-split");
	let project = down.name().to_string();

	let ran = run_podup(
		&down,
		&[
			"run",
			"--rm",
			"-i",
			"-T",
			"app",
			"sh",
			"-c",
			"cat >/dev/null; echo out; echo err >&2",
		],
		Some(b"x\n".to_vec()),
	);

	assert_eq!(
		ran.status,
		0,
		"stderr: {}",
		String::from_utf8_lossy(&ran.stderr)
	);
	assert_eq!(ran.stdout, b"out\n");
	let stderr = String::from_utf8_lossy(&ran.stderr);
	assert!(stderr.contains("err\n"), "stderr was {stderr:?}");
	assert!(
		!stderr.contains("out"),
		"stdout leaked into stderr: {stderr:?}"
	);
	assert_eq!(containers_left(&project), "", "--rm left a container");
}

#[tokio::test]
async fn run_detached_with_i_still_attaches_nothing() {
	let _client = match podman().await {
		Some(d) => d,
		None => return,
	};
	let down = piped_guard("pipe-detach");
	let project = down.name().to_string();

	let ran = run_podup(
		&down,
		&["run", "-d", "-i", "-T", "app", "sh", "-c", "sleep 30"],
		Some(b"x\n".to_vec()),
	);
	let left = containers_left(&project);
	remove_left(&project);

	assert_eq!(
		ran.status,
		0,
		"stderr: {}",
		String::from_utf8_lossy(&ran.stderr)
	);
	assert_eq!(
		String::from_utf8_lossy(&ran.stdout).lines().count(),
		1,
		"a detached run prints only the container name"
	);
	assert!(!left.is_empty(), "the detached container should be kept");
}

#[tokio::test]
async fn without_i_the_input_is_not_sent_and_the_run_ends_at_once() {
	let _client = match podman().await {
		Some(d) => d,
		None => return,
	};
	let down = piped_guard("pipe-noi");
	let project = down.name().to_string();

	let ran = run_podup(
		&down,
		&["run", "--rm", "-T", "app", "cat"],
		Some(b"ignored\n".to_vec()),
	);

	assert_eq!(
		ran.status,
		0,
		"stderr: {}",
		String::from_utf8_lossy(&ran.stderr)
	);
	assert!(
		ran.stdout.is_empty(),
		"the input reached the command without -i"
	);
	assert!(
		ran.elapsed < Duration::from_secs(60),
		"the run waited without -i: {:?}",
		ran.elapsed
	);
	assert_eq!(containers_left(&project), "", "--rm left a container");
}
