//! How the program is called, what it says when it cannot run, and that it stops when told to.

mod support;

use std::io::Read;
use std::process::{Child, Command, Output, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

use podup_ingress::policy::MAX_FILE_BYTES;
use support::{free_port, status, Filter, Upstream, OK};

const PROGRAM: &str = env!("CARGO_BIN_EXE_podup-ingress");

/// How long the program may take to exit in a test that expects it to exit.
const EXIT_WAIT: Duration = Duration::from_secs(5);

/// A program that was still running at its deadline. It was killed and reaped before it was given back.
struct Overdue {
	child: Child,
}

/// Reads a pipe of the program to its end on a thread of its own, so a full pipe cannot hold the program.
fn read_all<R: Read + Send + 'static>(pipe: Option<R>) -> Receiver<Vec<u8>> {
	let (sender, receiver) = channel();
	std::thread::spawn(move || {
		let mut got = Vec::new();
		if let Some(mut pipe) = pipe {
			let _ = pipe.read_to_end(&mut got);
		}
		let _ = sender.send(got);
	});
	receiver
}

fn collect(lines: Receiver<Vec<u8>>, wait: Duration) -> Vec<u8> {
	lines
		.recv_timeout(wait)
		.expect("the output of the program ends with the program")
}

/// Runs the program until it exits or `wait` has passed. A program still running at the deadline is killed through
/// the handle this test holds, and given back as overdue.
fn run_until(command: &mut Command, wait: Duration) -> Result<Output, Overdue> {
	let mut child = command
		.stdin(Stdio::null())
		.stdout(Stdio::piped())
		.stderr(Stdio::piped())
		.spawn()
		.expect("the program runs");
	let stdout = read_all(child.stdout.take());
	let stderr = read_all(child.stderr.take());
	let end = Instant::now() + wait;
	loop {
		if let Some(status) = child.try_wait().expect("the status is known") {
			return Ok(Output {
				status,
				stdout: collect(stdout, wait),
				stderr: collect(stderr, wait),
			});
		}
		if Instant::now() >= end {
			let _ = child.kill();
			let _ = child.wait();
			return Err(Overdue { child });
		}
		std::thread::sleep(Duration::from_millis(20));
	}
}

/// Runs the program and gives its output. The test fails when the program has not exited by the deadline.
fn run_with_deadline(command: &mut Command, wait: Duration) -> Output {
	match run_until(command, wait) {
		Ok(output) => output,
		Err(_) => panic!("the program did not exit within {wait:?}"),
	}
}

#[test]
fn without_an_argument_it_says_how_to_be_called() {
	let output = run_with_deadline(&mut Command::new(PROGRAM), EXIT_WAIT);
	assert_eq!(output.status.code(), Some(2));
	assert_eq!(
		String::from_utf8_lossy(&output.stderr),
		"podup-ingress: usage: podup-ingress <policy-file>\n"
	);
	assert!(output.stdout.is_empty());
}

#[test]
fn a_policy_that_does_not_parse() {
	let path = std::env::temp_dir().join(format!("podup-ingress-bad-{}", std::process::id()));
	std::fs::write(&path, "podup-ingress 1\nlisten 0\n").expect("written");
	let output = run_with_deadline(Command::new(PROGRAM).arg(&path), EXIT_WAIT);
	let stderr = String::from_utf8_lossy(&output.stderr);
	assert_eq!(output.status.code(), Some(2));
	assert!(stderr.starts_with("podup-ingress: "), "{stderr}");
	assert!(stderr.contains("line 2"), "{stderr}");
	assert!(output.stdout.is_empty());
}

#[cfg(target_os = "linux")]
#[test]
fn it_stops_when_told_to() {
	let mut filter = Filter::start(free_port(), "");
	let status = filter.stop();
	assert_eq!(status, Some(0));
	filter.line("\"event\":\"stopped\"");
}

#[cfg(target_os = "linux")]
#[test]
fn it_stops_on_an_interrupt_too() {
	let mut filter = Filter::start(free_port(), "");
	assert_eq!(filter.signal("INT"), Some(0));
	filter.line("\"event\":\"stopped\"");
}

#[test]
fn a_policy_file_one_byte_over_the_size_limit_is_refused_as_too_large() {
	let path = std::env::temp_dir().join(format!("podup-ingress-long-{}", std::process::id()));
	let mut text = String::from("podup-ingress 1\n");
	text.push_str(&"#".repeat(MAX_FILE_BYTES + 1 - text.len()));
	std::fs::write(&path, text).expect("written");
	let output = run_with_deadline(Command::new(PROGRAM).arg(&path), EXIT_WAIT);
	let _ = std::fs::remove_file(&path);
	assert_eq!(output.status.code(), Some(2));
	let stderr = String::from_utf8_lossy(&output.stderr);
	assert!(stderr.contains("the policy file is too large"), "{stderr}");
	assert!(output.stdout.is_empty());
}

#[test]
fn two_policy_files_are_a_usage_error() {
	let output = run_with_deadline(Command::new(PROGRAM).args(["a", "b"]), EXIT_WAIT);
	assert_eq!(output.status.code(), Some(2));
	assert_eq!(
		String::from_utf8_lossy(&output.stderr),
		"podup-ingress: usage: podup-ingress <policy-file>\n"
	);
}

#[test]
fn a_policy_file_that_does_not_exist_is_reported() {
	let path = std::env::temp_dir().join(format!("podup-ingress-missing-{}", std::process::id()));
	let output = run_with_deadline(Command::new(PROGRAM).arg(&path), EXIT_WAIT);
	assert_eq!(output.status.code(), Some(2));
	let stderr = String::from_utf8_lossy(&output.stderr);
	assert!(
		stderr.starts_with("podup-ingress: cannot read the policy file: "),
		"{stderr}"
	);
}

fn policy_path(name: &str, text: &str) -> std::path::PathBuf {
	let path = std::env::temp_dir().join(format!("podup-ingress-{name}-{}", std::process::id()));
	std::fs::write(&path, text).expect("written");
	path
}

#[test]
fn a_policy_without_listen_is_a_composition_error() {
	let path = policy_path(
		"nolisten",
		"podup-ingress 1\nupstream 127.0.0.1 9\npublic-host www.example.com\n",
	);
	let output = run_with_deadline(Command::new(PROGRAM).arg(&path), EXIT_WAIT);
	let _ = std::fs::remove_file(&path);
	assert_eq!(output.status.code(), Some(2));
	let stderr = String::from_utf8_lossy(&output.stderr);
	assert!(stderr.contains("listen is missing"), "{stderr}");
}

#[test]
fn a_listen_port_already_in_use_makes_serving_fail() {
	// The program binds the IPv4 wildcard address and nothing else. A listener on 127.0.0.1 does not stop a wildcard
	// bind on Windows or macOS, so the holder takes the same address the program takes: a second bind to the same
	// address and port fails on Linux, macOS and Windows alike.
	let held = std::net::TcpListener::bind("0.0.0.0:0").expect("a port");
	let port = held.local_addr().expect("its address").port();
	let text = format!(
		"podup-ingress 1\nlisten {port}\nupstream 127.0.0.1 9\npublic-host www.example.com\n"
	);
	let path = policy_path("busy", &text);
	let output = run_with_deadline(Command::new(PROGRAM).arg(&path), EXIT_WAIT);
	let _ = std::fs::remove_file(&path);
	assert_eq!(output.status.code(), Some(1));
	let stderr = String::from_utf8_lossy(&output.stderr);
	assert!(
		stderr.starts_with("podup-ingress: cannot serve: "),
		"{stderr}"
	);
}

#[test]
fn a_policy_file_of_exactly_the_size_limit_is_read_and_fails_on_its_own_line() {
	let header = "podup-ingress 1\n";
	let tail = "bogus line\n";
	let padding = format!(
		"#{}\n",
		"a".repeat(MAX_FILE_BYTES - header.len() - tail.len() - 2)
	);
	let path = policy_path("exact", &format!("{header}{padding}{tail}"));
	let output = run_with_deadline(Command::new(PROGRAM).arg(&path), EXIT_WAIT);
	let _ = std::fs::remove_file(&path);
	assert_eq!(output.status.code(), Some(2));
	let stderr = String::from_utf8_lossy(&output.stderr);
	assert!(stderr.contains("line 3"), "{stderr}");
	assert!(stderr.contains("unknown directive"), "{stderr}");
	assert!(!stderr.contains("too large"), "{stderr}");
}

#[test]
fn a_policy_file_that_is_not_text_is_refused_with_its_reason() {
	let path = std::env::temp_dir().join(format!("podup-ingress-binary-{}", std::process::id()));
	std::fs::write(&path, [0xffu8]).expect("written");
	let output = run_with_deadline(Command::new(PROGRAM).arg(&path), EXIT_WAIT);
	let _ = std::fs::remove_file(&path);
	assert_eq!(output.status.code(), Some(2));
	assert_eq!(
		String::from_utf8_lossy(&output.stderr),
		"podup-ingress: cannot read the policy file: the policy file is not text\n"
	);
	assert!(output.stdout.is_empty());
}

#[test]
fn a_rule_that_names_a_set_that_was_never_written_is_refused() {
	let held = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
	let port = held.local_addr().expect("its address").port();
	let text = format!(
		"podup-ingress 1\nlisten {port}\nupstream 127.0.0.1 9\npublic-host www.example.com\ndeny a.x prefix=/admin,@missing\n"
	);
	let path = policy_path("missing", &text);
	let output = run_with_deadline(Command::new(PROGRAM).arg(&path), EXIT_WAIT);
	let _ = std::fs::remove_file(&path);
	assert_eq!(output.status.code(), Some(2));
	let stderr = String::from_utf8_lossy(&output.stderr);
	assert!(
		stderr.contains("the rule a.x names the set missing, which was never written"),
		"{stderr}"
	);
}

#[test]
fn the_deadline_stops_a_program_that_never_exits() {
	let text = format!(
		"podup-ingress 1\nlisten {}\nupstream 127.0.0.1 9\npublic-host www.example.com\n",
		free_port()
	);
	let path = policy_path("forever", &text);
	let wait = Duration::from_millis(300);
	let started = Instant::now();
	let Err(mut overdue) = run_until(Command::new(PROGRAM).arg(&path), wait) else {
		panic!("the program exited on its own");
	};
	let took = started.elapsed();
	let _ = std::fs::remove_file(&path);
	assert!(
		took < wait + Duration::from_millis(1500),
		"the program was given up after {took:?}"
	);
	let status = overdue
		.child
		.try_wait()
		.expect("the status is known")
		.expect("the program was stopped");
	assert!(!status.success(), "{status:?}");
}

#[test]
fn a_start_on_a_held_port_moves_to_another() {
	let held = std::net::TcpListener::bind("0.0.0.0:0").expect("a port");
	let taken = held.local_addr().expect("its address").port();
	let upstream = Upstream::start(OK);
	let mut first = Some(taken);
	let filter = Filter::start_from(|| first.take().unwrap_or_else(free_port), upstream.port, "");
	assert_eq!(first, None);
	assert_ne!(filter.port(), taken);
	let got = filter.send(b"GET / HTTP/1.1\r\nHost: www.example.com\r\n\r\n");
	assert_eq!(status(&got), 200);
}

#[test]
#[should_panic(expected = "unknown directive")]
fn a_start_the_program_refuses_says_what_the_program_said() {
	Filter::start(free_port(), "bogus line\n");
}

#[test]
fn two_hundred_free_ports_are_different_and_in_the_range() {
	let ports: std::collections::HashSet<u16> = (0..200).map(|_| free_port()).collect();
	let inside = ports.iter().all(|port| (20000..30000).contains(port));
	assert!(ports.len() == 200 && inside, "{ports:?}");
}

#[test]
fn a_port_passed_over_does_not_repeat_the_next_one() {
	let first = free_port();
	let held: Vec<_> = (1..=3)
		.filter_map(|step| std::net::TcpListener::bind(("127.0.0.1", first + step)).ok())
		.collect();
	let ports: Vec<u16> = (0..6).map(|_| free_port()).collect();
	let different: std::collections::HashSet<u16> = ports.iter().copied().collect();
	assert_eq!(
		different.len(),
		ports.len(),
		"{ports:?} with {} held",
		held.len()
	);
}
