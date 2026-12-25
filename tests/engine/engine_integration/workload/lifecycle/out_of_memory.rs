//! Real-engine checks that `--wait` distinguishes an OOM kill from a signal.

use super::*;

/// Whether the engine has marked the container as OOM-killed, read out of band
/// with the podman CLI the way the sibling lifecycle tests read engine state.
fn engine_marks_oom(container: &str) -> bool {
	let out = std::process::Command::new("podman")
		.args(["inspect", container, "--format", "{{.State.OOMKilled}}"])
		.output()
		.expect("run podman inspect");
	String::from_utf8_lossy(&out.stdout).trim() == "true"
}

/// The wait must agree with the engine's own OOM flag. The flag is read after
/// the wait returns and before `down`, so the expected error follows what the
/// engine says about that container. When the flag is not set for a given kill
/// the run does not exercise the property, so it is tried again with a fresh
/// project, up to five times.
#[tokio::test]
async fn wait_reports_out_of_memory() {
	for attempt in 1..=5 {
		let client = match podman().await {
			Some(client) => client,
			None => return,
		};
		let project = proj(&format!("oomwait{attempt}"));
		let container = format!("{project}-s-1");
		let engine = Engine::new(client, project);
		let file = parse_str(
			"services:\n  s:\n    image: alpine:latest\n    command: [\"sh\", \"-c\", \"sleep 1; tail /dev/zero\"]\n    restart: \"no\"\n    mem_limit: 32m\n    memswap_limit: 32m\n    healthcheck:\n      test: [\"CMD\", \"false\"]\n      start_period: 30s\n",
		)
		.unwrap();

		let up = engine.up(&file).await;
		let result = match up {
			Ok(_) => engine.wait_services_healthy(&file, &[]).await,
			Err(error) => Err(error),
		};
		let marked = engine_marks_oom(&container);
		let _ = engine.down(&file).await;

		if marked {
			assert!(
				matches!(
					result,
					Err(podup::ComposeError::WaitServiceOutOfMemory { code: 137, .. })
				),
				"the engine marked {container} as OOM-killed, but the wait returned {result:?}"
			);
			return;
		}
		assert!(
			matches!(
				result,
				Err(podup::ComposeError::WaitServiceExited { code: 137, .. })
			),
			"the engine did not mark {container} as OOM-killed, so the wait must report a plain exit with code 137, got {result:?}"
		);
	}
	panic!(
		"the engine did not mark any of five kills as out-of-memory: State.OOMKilled stayed false on every attempt"
	);
}

#[tokio::test]
async fn an_exit_code_of_137_alone_is_not_reported_as_out_of_memory() {
	let client = match podman().await {
		Some(client) => client,
		None => return,
	};
	let project = proj("sigwait");
	let engine = Engine::new(client, project);
	let file = parse_str(
		"services:\n  s:\n    image: alpine:latest\n    command: [\"sh\", \"-c\", \"sleep 1; exit 137\"]\n    restart: \"no\"\n    healthcheck:\n      test: [\"CMD\", \"false\"]\n      start_period: 30s\n",
	)
	.unwrap();

	engine.up(&file).await.unwrap();
	let result = engine.wait_services_healthy(&file, &[]).await;
	let _ = engine.down(&file).await;
	match result {
		Err(error @ podup::ComposeError::WaitServiceExited { code: 137, .. }) => {
			let text = error.to_string();
			assert!(!text.contains("memory") && !text.contains("OOM"));
		}
		other => panic!("expected WaitServiceExited with code 137, got {other:?}"),
	}
}
