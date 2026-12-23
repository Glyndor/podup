//! CLI binary integration tests for what `run` leaves behind: the one-off
//! container is removed when it ends, unless `--no-rm` asks to keep it, and
//! `--name` picks its name. Checked against the containers Podman holds.
use super::*;
use std::process::Command;

fn container_exists(name: &str) -> bool {
	Command::new("podman")
		.args(["container", "exists", name])
		.status()
		.expect("run podman container exists")
		.success()
}

/// Removes the container on drop, so a failed assertion leaves nothing behind.
struct Container(String);

impl Drop for Container {
	fn drop(&mut self) {
		let _ = Command::new("podman")
			.args(["rm", "-f", "-t", "0", &self.0])
			.output();
	}
}

const COMPOSE: &str = "services:\n  web:\n    image: alpine:latest\n";

#[tokio::test]
async fn cli_run_removes_the_one_off_container_by_default_and_with_rm() {
	if super::podman().await.is_none() {
		return;
	}
	let guard = super::DownGuard::new("runrm", COMPOSE);
	let (c, proj) = (guard.compose_path(), guard.name());
	for (tag, flag) in [("default", None), ("explicit", Some("--rm"))] {
		let name = format!("{proj}-rm-{tag}");
		let _container = Container(name.clone());
		let mut args = vec!["-f", c, "-p", proj, "run"];
		args.extend(flag);
		args.extend(["--name", &name, "web", "true"]);
		run_ok(&args);
		assert!(
			!container_exists(&name),
			"{tag}: the one-off container must be gone once it has ended"
		);
	}
}

#[tokio::test]
async fn cli_run_no_rm_keeps_the_container_under_the_name_it_was_given() {
	if super::podman().await.is_none() {
		return;
	}
	let guard = super::DownGuard::new("runnorm", COMPOSE);
	let (c, proj) = (guard.compose_path(), guard.name());
	let name = format!("{proj}-kept");
	let _container = Container(name.clone());

	run_ok(&[
		"-f", c, "-p", proj, "run", "--no-rm", "--name", &name, "web", "true",
	]);
	assert!(
		container_exists(&name),
		"--no-rm must keep the container, named by --name"
	);
}
