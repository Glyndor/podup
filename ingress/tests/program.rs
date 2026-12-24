//! How the program is called, what it says when it cannot run, and that it stops when told to.

mod support;

use std::process::Command;

use podup_ingress::policy::MAX_FILE_BYTES;
use support::{free_port, Filter};

const PROGRAM: &str = env!("CARGO_BIN_EXE_podup-ingress");

#[test]
fn without_an_argument_it_says_how_to_be_called() {
	let output = Command::new(PROGRAM).output().expect("the program runs");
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
	let output = Command::new(PROGRAM)
		.arg(&path)
		.output()
		.expect("the program runs");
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
	let output = Command::new(PROGRAM)
		.arg(&path)
		.output()
		.expect("the program runs");
	let _ = std::fs::remove_file(&path);
	assert_eq!(output.status.code(), Some(2));
	let stderr = String::from_utf8_lossy(&output.stderr);
	assert!(stderr.contains("the policy file is too large"), "{stderr}");
	assert!(output.stdout.is_empty());
}

#[test]
fn two_policy_files_are_a_usage_error() {
	let output = Command::new(PROGRAM)
		.args(["a", "b"])
		.output()
		.expect("the program runs");
	assert_eq!(output.status.code(), Some(2));
	assert_eq!(
		String::from_utf8_lossy(&output.stderr),
		"podup-ingress: usage: podup-ingress <policy-file>\n"
	);
}

#[test]
fn a_policy_file_that_does_not_exist_is_reported() {
	let path = std::env::temp_dir().join(format!("podup-ingress-missing-{}", std::process::id()));
	let output = Command::new(PROGRAM)
		.arg(&path)
		.output()
		.expect("the program runs");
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
	let output = Command::new(PROGRAM)
		.arg(&path)
		.output()
		.expect("the program runs");
	let _ = std::fs::remove_file(&path);
	assert_eq!(output.status.code(), Some(2));
	let stderr = String::from_utf8_lossy(&output.stderr);
	assert!(stderr.contains("listen is missing"), "{stderr}");
}

#[test]
fn a_listen_port_already_in_use_makes_serving_fail() {
	let held = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
	let port = held.local_addr().expect("its address").port();
	let text = format!(
		"podup-ingress 1\nlisten {port}\nupstream 127.0.0.1 9\npublic-host www.example.com\n"
	);
	let path = policy_path("busy", &text);
	let output = Command::new(PROGRAM)
		.arg(&path)
		.output()
		.expect("the program runs");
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
	let output = Command::new(PROGRAM)
		.arg(&path)
		.output()
		.expect("the program runs");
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
	let output = Command::new(PROGRAM)
		.arg(&path)
		.output()
		.expect("the program runs");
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
	let output = Command::new(PROGRAM)
		.arg(&path)
		.output()
		.expect("the program runs");
	let _ = std::fs::remove_file(&path);
	assert_eq!(output.status.code(), Some(2));
	let stderr = String::from_utf8_lossy(&output.stderr);
	assert!(
		stderr.contains("the rule a.x names the set missing, which was never written"),
		"{stderr}"
	);
}
