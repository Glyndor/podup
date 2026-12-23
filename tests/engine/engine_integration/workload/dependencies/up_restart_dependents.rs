//! `up` restarts the dependents of a container it replaces: `web` declares
//! `depends_on.fpm.restart: true`, so when `up --force-recreate fpm` replaces
//! `fpm`, `web` is restarted too, as `restart fpm` already does. A plain `up`
//! that changes nothing restarts nobody.

use super::*;

const YAML: &str = "services:\n  fpm:\n    image: alpine:latest\n    command: [\"sleep\", \"infinity\"]\n  web:\n    image: alpine:latest\n    command: [\"sleep\", \"infinity\"]\n    depends_on:\n      fpm:\n        condition: service_started\n        restart: true\n";

/// The container ID and `StartedAt` of the replica of `service` in `proj`.
fn replica(proj: &str, service: &str) -> (String, String) {
	let listing = std::process::Command::new("podman")
		.args(["ps", "-a", "--format", "{{.ID}} {{.Names}}"])
		.output()
		.expect("run podman ps");
	let prefix = format!("{proj}-{service}");
	let id = String::from_utf8_lossy(&listing.stdout)
		.lines()
		.filter_map(|line| line.split_once(' '))
		.find(|(_, name)| name.starts_with(&prefix))
		.map(|(id, _)| id.to_string())
		.unwrap_or_else(|| panic!("no container for {prefix}"));
	let started = std::process::Command::new("podman")
		.args(["inspect", &id, "--format", "{{.State.StartedAt}}"])
		.output()
		.expect("run podman inspect");
	(
		id,
		String::from_utf8_lossy(&started.stdout).trim().to_string(),
	)
}

#[tokio::test]
async fn up_restarts_dependent_when_it_replaces_the_dependency() {
	let client = match podman().await {
		Some(d) => d,
		None => return,
	};
	let guard = super::DownGuard::new("uprd", YAML);
	let proj = guard.name();
	let engine = Engine::with_base_dir(client, proj.to_owned(), guard.dir());
	let file = parse_str(YAML).unwrap();

	engine.up(&file).await.unwrap();
	let (web_id, web_started) = replica(proj, "web");

	// Replace fpm only. web is not named, and must be restarted anyway.
	let forced = engine
		.up_with_options(
			&file,
			false,
			&[],
			&["fpm".to_string()],
			false,
			true,
			false,
			false,
		)
		.await;
	let (web_id_after, web_started_after) = replica(proj, "web");

	// An up that changes nothing replaces nothing, so web must not restart.
	let unchanged = engine.up(&file).await;
	let (web_id_still, web_started_still) = replica(proj, "web");

	forced.expect("forced recreate of fpm must succeed");
	unchanged.expect("plain up must succeed");
	assert_eq!(web_id_after, web_id, "web is restarted, not recreated");
	assert_ne!(
		web_started_after, web_started,
		"web must restart when its dependency fpm is replaced"
	);
	assert_eq!(web_id_still, web_id_after);
	assert_eq!(
		web_started_still, web_started_after,
		"an up with no change must not restart web"
	);
}
