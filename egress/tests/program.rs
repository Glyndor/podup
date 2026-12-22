//! Tests of the `podup-egress` program: how it is called, what it says when it cannot run, and that it stops when it
//! is told to.

use std::path::{Path, PathBuf};
use std::process::Command;

const PROGRAM: &str = env!("CARGO_BIN_EXE_podup-egress");
const USAGE: &str = "podup-egress: usage: podup-egress <rules-file>\n";

/// A folder for the files of one test, under the temporary directory, named with the process id.
fn scratch(test: &str) -> PathBuf {
	let dir = std::env::temp_dir().join(format!("podup-egress-{}-{test}", std::process::id()));
	std::fs::create_dir_all(&dir).expect("a scratch folder");
	dir
}

/// Writes `text` to a file called `name` in `dir` and returns its path.
fn write_file(dir: &Path, name: &str, text: &str) -> PathBuf {
	let path = dir.join(name);
	std::fs::write(&path, text).expect("the file is written");
	path
}

/// Text of a captured stream.
fn text(bytes: &[u8]) -> String {
	String::from_utf8_lossy(bytes).into_owned()
}

#[test]
fn without_an_argument_it_says_how_to_be_called() {
	let output = Command::new(PROGRAM).output().expect("the program runs");
	assert_eq!(output.status.code(), Some(2));
	assert_eq!(text(&output.stderr), USAGE);
	assert!(output.stdout.is_empty());
}

#[test]
fn with_two_arguments_too() {
	let output = Command::new(PROGRAM)
		.args(["one.rules", "two.rules"])
		.output()
		.expect("the program runs");
	assert_eq!(output.status.code(), Some(2));
	assert_eq!(text(&output.stderr), USAGE);
	assert!(output.stdout.is_empty());
}

#[test]
fn a_rules_file_that_is_missing() {
	let dir = scratch("missing");
	let output = Command::new(PROGRAM)
		.arg(dir.join("missing.rules"))
		.output()
		.expect("the program runs");
	assert_eq!(output.status.code(), Some(2));
	assert!(
		text(&output.stderr).starts_with("podup-egress: cannot read the rules file:"),
		"stderr: {}",
		text(&output.stderr)
	);
	assert!(output.stdout.is_empty());
}

#[test]
fn a_rules_file_that_does_not_parse() {
	let dir = scratch("unparsed");
	let path = write_file(&dir, "bad.rules", "listen 3128\n");
	let output = Command::new(PROGRAM)
		.arg(&path)
		.output()
		.expect("the program runs");
	let stderr = text(&output.stderr);
	assert_eq!(output.status.code(), Some(2));
	assert!(stderr.starts_with("podup-egress: "), "stderr: {stderr}");
	assert_eq!(stderr.trim_end().lines().count(), 1, "stderr: {stderr}");
	assert!(output.stdout.is_empty());
	let _ = std::fs::remove_dir_all(&dir);
}

/// A port that was free a moment ago.
#[cfg(target_os = "linux")]
fn free_port() -> u16 {
	use std::net::TcpListener;
	let listener = TcpListener::bind("127.0.0.1:0").expect("a free port");
	listener.local_addr().expect("its address").port()
}

/// Reads lines into `heard` until one contains `needle`, for up to `wait`. True when one did.
#[cfg(target_os = "linux")]
fn wait_for_line(
	lines: &std::sync::mpsc::Receiver<String>,
	heard: &mut Vec<String>,
	needle: &str,
	wait: std::time::Duration,
) -> bool {
	let deadline = std::time::Instant::now() + wait;
	while let Some(left) = deadline.checked_duration_since(std::time::Instant::now()) {
		match lines.recv_timeout(left) {
			Ok(line) => {
				let found = line.contains(needle);
				heard.push(line);
				if found {
					return true;
				}
			}
			Err(_) => return false,
		}
	}
	false
}

#[cfg(target_os = "linux")]
#[test]
fn it_stops_when_told_to() {
	use std::io::{BufRead, Read, Write};
	use std::process::Stdio;
	use std::sync::mpsc::channel;
	use std::time::{Duration, Instant};

	let dir = scratch("stops");
	let port = free_port();
	let rules = write_file(
		&dir,
		"stops.rules",
		&format!("podup-egress 1\nlisten {port}\n"),
	);
	let mut child = Command::new(PROGRAM)
		.arg(&rules)
		.stdin(Stdio::null())
		.stdout(Stdio::piped())
		.stderr(Stdio::piped())
		.spawn()
		.expect("the program starts");
	let stdout = child.stdout.take().expect("the output is piped");
	let (sender, lines) = channel::<String>();
	std::thread::spawn(move || {
		for line in std::io::BufReader::new(stdout).lines() {
			match line {
				Ok(line) => {
					if sender.send(line).is_err() {
						break;
					}
				}
				Err(_) => break,
			}
		}
	});
	let mut heard = Vec::new();
	let listening = wait_for_line(
		&lines,
		&mut heard,
		"\"event\":\"listening\"",
		Duration::from_secs(5),
	);
	if !listening {
		if child.try_wait().expect("the status is known").is_none() {
			let _ = child.kill();
			let _ = child.wait();
			panic!("the program did not start listening within 5 s");
		}
		let mut errors = String::new();
		if let Some(mut stderr) = child.stderr.take() {
			let _ = stderr.read_to_string(&mut errors);
		}
		let _ = std::fs::remove_dir_all(&dir);
		if errors.starts_with("podup-egress: cannot serve:") {
			let _ = writeln!(
				std::io::stderr(),
				"the machine has no route to the outside, so this test does not apply here: {errors}"
			);
			return;
		}
		panic!("the program stopped before it listened: {errors}");
	}
	let sent = Command::new("kill")
		.args(["-TERM", &child.id().to_string()])
		.status()
		.expect("kill runs");
	assert!(sent.success(), "kill could not send the signal");
	let deadline = Instant::now() + Duration::from_secs(10);
	let status = loop {
		if let Some(status) = child.try_wait().expect("the status is known") {
			break status;
		}
		if Instant::now() >= deadline {
			let _ = child.kill();
			let _ = child.wait();
			panic!("the program did not stop within 10 s");
		}
		std::thread::sleep(Duration::from_millis(50));
	};
	while let Ok(line) = lines.recv_timeout(Duration::from_secs(5)) {
		heard.push(line);
	}
	let _ = std::fs::remove_dir_all(&dir);
	assert_eq!(status.code(), Some(0));
	assert!(
		heard
			.last()
			.is_some_and(|line| line.contains("\"event\":\"stopped\"")),
		"last line: {:?}",
		heard.last()
	);
}

#[test]
fn a_rules_file_that_is_not_text() {
	let dir = scratch("not-text");
	let path = dir.join("binary.rules");
	std::fs::write(&path, [0xFFu8, 0xFE]).expect("the file is written");
	let output = Command::new(PROGRAM)
		.arg(&path)
		.output()
		.expect("the program runs");
	assert_eq!(output.status.code(), Some(2));
	assert!(
		text(&output.stderr).starts_with("podup-egress: cannot read the rules file:"),
		"stderr: {}",
		text(&output.stderr)
	);
	assert!(output.stdout.is_empty());
	let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_rules_path_that_is_a_folder() {
	let dir = scratch("folder");
	let output = Command::new(PROGRAM)
		.arg(&dir)
		.output()
		.expect("the program runs");
	assert_eq!(output.status.code(), Some(2));
	assert!(
		text(&output.stderr).starts_with("podup-egress: cannot read the rules file:"),
		"stderr: {}",
		text(&output.stderr)
	);
	assert!(output.stdout.is_empty());
	let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_port_that_is_taken() {
	use std::net::TcpListener;
	use std::process::Stdio;
	use std::time::{Duration, Instant};

	let dir = scratch("taken");
	let held = TcpListener::bind("0.0.0.0:0").expect("a listener that holds a port");
	let port = held.local_addr().expect("its address").port();
	let rules = write_file(
		&dir,
		"taken.rules",
		&format!("podup-egress 1\nlisten {port}\n"),
	);
	let mut child = Command::new(PROGRAM)
		.arg(&rules)
		.stdin(Stdio::null())
		.stdout(Stdio::piped())
		.stderr(Stdio::piped())
		.spawn()
		.expect("the program starts");
	let deadline = Instant::now() + Duration::from_secs(10);
	loop {
		if child.try_wait().expect("the status is known").is_some() {
			break;
		}
		if Instant::now() >= deadline {
			let _ = child.kill();
			let _ = child.wait();
			panic!("the program did not exit within 10 s");
		}
		std::thread::sleep(Duration::from_millis(50));
	}
	let output = child.wait_with_output().expect("the output is read");
	drop(held);
	assert_eq!(output.status.code(), Some(1));
	assert!(
		text(&output.stderr).starts_with("podup-egress: cannot serve:"),
		"stderr: {}",
		text(&output.stderr)
	);
	assert!(output.stdout.is_empty());
	let _ = std::fs::remove_dir_all(&dir);
}
