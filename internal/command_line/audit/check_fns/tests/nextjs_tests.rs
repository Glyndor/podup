use std::fs;
use std::path::Path;

use super::super::super::tests::report_in;
use crate::audit::Severity;

const CHECK: &str = "nextjs_without_ingress_filter";

const DIGEST: &str = "sha256:0000000000000000000000000000000000000000000000000000000000000000";

/// A built service with one published port and the given command line.
fn app(command: Option<&str>, ports: bool, pack: bool) -> String {
	let mut yaml = String::from("services:\n  web:\n    build: .\n");
	if let Some(command) = command {
		yaml.push_str(&format!("    command: {command}\n"));
	}
	if ports {
		yaml.push_str("    ports: [\"3000:3000\"]\n");
	}
	if pack {
		yaml.push_str(&format!(
			"    x-podup-ingress:\n      policy: ./ingress.policy\n      port: 3000\n      publish: \"127.0.0.1:8080\"\n      pack: {{name: nextjs, version: \"1.0.0\", digest: \"{DIGEST}\"}}\n"
		));
	}
	yaml
}

fn reported(yaml: &str, dir: &Path) -> Vec<String> {
	report_in(yaml, dir)
		.into_iter()
		.filter(|f| f.check == CHECK)
		.map(|f| f.reason)
		.collect()
}

fn project_with_next_dependency() -> tempfile::TempDir {
	let dir = tempfile::tempdir().unwrap();
	fs::write(
		dir.path().join("package.json"),
		r#"{"name":"shop","dependencies":{"next":"14.2.3","react":"18.3.1"}}"#,
	)
	.unwrap();
	dir
}

fn project_with_build_folder() -> tempfile::TempDir {
	let dir = tempfile::tempdir().unwrap();
	fs::create_dir(dir.path().join(".next")).unwrap();
	dir
}

#[test]
fn a_published_app_that_lists_next_is_reported() {
	let dir = project_with_next_dependency();
	let found = reported(&app(None, true, false), dir.path());
	assert_eq!(found.len(), 1, "{found:?}");
	assert!(found[0].contains("nextjs pack"), "{}", found[0]);
	assert!(found[0].contains("x-podup-ingress"), "{}", found[0]);
	let all = report_in(&app(None, true, false), dir.path());
	let ours: Vec<_> = all.iter().filter(|f| f.check == CHECK).collect();
	assert_eq!(ours[0].severity, Severity::Low);
}

#[test]
fn a_published_built_server_is_reported_by_its_command() {
	for command in [
		"[next, start]",
		"[node, server.js]",
		"[/usr/bin/next, start]",
	] {
		let dir = project_with_build_folder();
		let found = reported(&app(Some(command), true, false), dir.path());
		assert_eq!(found.len(), 1, "{command}: {found:?}");
	}
}

#[test]
fn an_app_without_a_published_port_is_not_reported() {
	let dir = project_with_next_dependency();
	assert!(reported(&app(None, false, false), dir.path()).is_empty());
	let built = project_with_build_folder();
	assert!(reported(&app(Some("[next, start]"), false, false), built.path()).is_empty());
}

#[test]
fn an_app_that_does_not_use_next_is_not_reported() {
	let dir = tempfile::tempdir().unwrap();
	fs::write(
		dir.path().join("package.json"),
		r#"{"dependencies":{"express":"4.19.2"}}"#,
	)
	.unwrap();
	assert!(reported(&app(None, true, false), dir.path()).is_empty());
	// A `.next` folder alone is not enough: the command must start the server.
	let built = project_with_build_folder();
	assert!(reported(&app(Some("[node, index.js]"), true, false), built.path()).is_empty());
	// A server command without the `.next` folder is not a built app.
	let unbuilt = tempfile::tempdir().unwrap();
	assert!(reported(&app(Some("[next, start]"), true, false), unbuilt.path()).is_empty());
}

#[test]
fn a_service_with_the_nextjs_pack_is_not_reported_and_the_control_is() {
	let dir = project_with_next_dependency();
	assert!(reported(&app(None, true, true), dir.path()).is_empty());
	assert_eq!(reported(&app(None, true, false), dir.path()).len(), 1);
}

/// A project whose `package.json` has the given `dependencies` text.
fn project_with_dependencies(dependencies: &str) -> tempfile::TempDir {
	let dir = tempfile::tempdir().unwrap();
	fs::write(
		dir.path().join("package.json"),
		format!("{{\"name\":\"shop\",\"dependencies\":{dependencies}}}"),
	)
	.unwrap();
	dir
}

#[test]
fn a_next_entry_that_is_null_a_number_or_empty_is_not_read_as_next() {
	for dependencies in [r#"{"next":null}"#, r#"{"next":14}"#, r#"{"next":""}"#] {
		let dir = project_with_dependencies(dependencies);
		assert!(
			reported(&app(None, true, false), dir.path()).is_empty(),
			"{dependencies} must not count as Next.js"
		);
	}
}

#[test]
fn a_broken_package_json_is_not_read_as_next() {
	let dir = tempfile::tempdir().unwrap();
	fs::write(
		dir.path().join("package.json"),
		"{ \"dependencies\": { \"next\"",
	)
	.unwrap();
	assert!(reported(&app(None, true, false), dir.path()).is_empty());
}

#[test]
fn an_oversized_package_json_is_not_read_as_next() {
	let dir = tempfile::tempdir().unwrap();
	let padding = "x".repeat(300 * 1024);
	fs::write(
		dir.path().join("package.json"),
		format!(r#"{{"dependencies":{{"next":"14.2.3"}},"pad":"{padding}"}}"#),
	)
	.unwrap();
	assert!(reported(&app(None, true, false), dir.path()).is_empty());
}

#[test]
fn an_image_only_service_is_not_read() {
	let dir = project_with_next_dependency();
	let yaml = "services:\n  web:\n    image: shop:1\n    ports: [\"3000:3000\"]\n    command: [next, start]\n";
	assert!(reported(yaml, dir.path()).is_empty());
}

/// Runs `reported` on a thread and fails when it has not returned in 10 seconds:
/// the failure under test is a read of a FIFO that never ends.
#[cfg(unix)]
fn reported_within_budget(yaml: String, dir: std::path::PathBuf) -> Vec<String> {
	let (tx, rx) = std::sync::mpsc::channel();
	std::thread::spawn(move || {
		let _ = tx.send(reported(&yaml, &dir));
	});
	rx.recv_timeout(std::time::Duration::from_secs(10))
		.expect("the check did not return within 10 seconds")
}

/// Makes a FIFO at `path` with the `mkfifo` tool; the binary forbids `unsafe`.
#[cfg(unix)]
fn make_fifo(path: &Path) {
	let status = std::process::Command::new("mkfifo")
		.arg(path)
		.status()
		.expect("mkfifo");
	assert!(status.success(), "mkfifo failed");
}

#[cfg(unix)]
#[test]
fn a_package_json_that_is_a_fifo_is_skipped_without_blocking() {
	let dir = tempfile::tempdir().unwrap();
	make_fifo(&dir.path().join("package.json"));
	let found = reported_within_budget(app(None, true, false), dir.path().to_path_buf());
	assert!(found.is_empty(), "{found:?}");
}

#[cfg(unix)]
#[test]
fn a_package_json_that_links_to_a_fifo_is_skipped_without_blocking() {
	let dir = tempfile::tempdir().unwrap();
	let fifo = dir.path().join("pipe");
	make_fifo(&fifo);
	std::os::unix::fs::symlink(&fifo, dir.path().join("package.json")).unwrap();
	let found = reported_within_budget(app(None, true, false), dir.path().to_path_buf());
	assert!(found.is_empty(), "{found:?}");
}

#[cfg(unix)]
#[test]
fn a_package_json_that_is_a_directory_is_skipped() {
	let dir = tempfile::tempdir().unwrap();
	fs::create_dir(dir.path().join("package.json")).unwrap();
	let found = reported_within_budget(app(None, true, false), dir.path().to_path_buf());
	assert!(found.is_empty(), "{found:?}");
}

#[cfg(unix)]
#[test]
fn a_package_json_that_links_to_a_regular_file_listing_next_is_reported() {
	let dir = tempfile::tempdir().unwrap();
	let real = dir.path().join("real.json");
	fs::write(&real, r#"{"dependencies":{"next":"14.2.3"}}"#).unwrap();
	std::os::unix::fs::symlink(&real, dir.path().join("package.json")).unwrap();
	let found = reported_within_budget(app(None, true, false), dir.path().to_path_buf());
	assert_eq!(found.len(), 1, "{found:?}");
}

/// A published app that declares its ingress policy and no pack.
fn app_with_policy_and_no_pack() -> String {
	String::from(
		"services:\n  web:\n    build: .\n    ports: [\"3000:3000\"]\n    x-podup-ingress:\n      policy: ./ingress.policy\n      port: 3000\n      publish: \"127.0.0.1:8080\"\n",
	)
}

/// A package.json of exactly `len` bytes that lists Next.js in `dependencies`,
/// the rest of the bytes being padding inside a string.
fn package_json_of_len(len: usize) -> String {
	let head = r#"{"dependencies":{"next":"14.2.3"},"pad":""}"#;
	let mut text = head.to_string();
	text.insert_str(head.len() - 2, &"x".repeat(len - head.len()));
	assert_eq!(text.len(), len);
	text
}

#[test]
fn a_policy_without_a_pack_that_lists_next_is_reported_once() {
	let dir = project_with_next_dependency();
	let found = reported(&app_with_policy_and_no_pack(), dir.path());
	assert_eq!(found.len(), 1, "{found:?}");
	assert!(found[0].contains("nextjs pack"), "{}", found[0]);
}

#[test]
fn a_next_listed_only_in_dev_dependencies_is_not_reported() {
	let dir = tempfile::tempdir().unwrap();
	fs::write(
		dir.path().join("package.json"),
		r#"{"name":"shop","devDependencies":{"next":"14.2.3"}}"#,
	)
	.unwrap();
	assert!(reported(&app(None, true, false), dir.path()).is_empty());
}

#[test]
fn a_package_json_of_exactly_the_limit_that_lists_next_is_reported() {
	let dir = tempfile::tempdir().unwrap();
	fs::write(
		dir.path().join("package.json"),
		package_json_of_len(256 * 1024),
	)
	.unwrap();
	let found = reported(&app(None, true, false), dir.path());
	assert_eq!(found.len(), 1, "{found:?}");
}

#[test]
fn a_package_json_one_byte_over_the_limit_is_not_read() {
	let dir = tempfile::tempdir().unwrap();
	fs::write(
		dir.path().join("package.json"),
		package_json_of_len(256 * 1024 + 1),
	)
	.unwrap();
	assert!(reported(&app(None, true, false), dir.path()).is_empty());
}

#[test]
fn a_package_json_whose_shape_does_not_hold_a_next_dependency_is_not_read_as_next() {
	let contents = [
		r#"[{"dependencies":{"next":"14.2.3"}}]"#,
		r#"{"dependencies":["next"]}"#,
		r#"{"dependencies":"next"}"#,
		r#"{"workspaces":{"app":{"dependencies":{"next":"14.2.3"}}}}"#,
	];
	for text in contents {
		let dir = tempfile::tempdir().unwrap();
		fs::write(dir.path().join("package.json"), text).unwrap();
		let found = reported(&app(None, true, false), dir.path());
		assert!(found.is_empty(), "{text}: {found:?}");
	}
}
