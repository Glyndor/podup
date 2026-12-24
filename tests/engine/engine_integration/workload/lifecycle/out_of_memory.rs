//! Real-engine checks that `--wait` distinguishes an OOM kill from a signal.

use super::*;

#[tokio::test]
async fn wait_reports_out_of_memory() {
	let client = match podman().await {
		Some(client) => client,
		None => return,
	};
	let project = proj("oomwait");
	let engine = Engine::new(client, project);
	let file = parse_str(
		"services:\n  s:\n    image: alpine:latest\n    command: [\"sh\", \"-c\", \"sleep 1; tail /dev/zero\"]\n    restart: \"no\"\n    mem_limit: 32m\n    memswap_limit: 32m\n    healthcheck:\n      test: [\"CMD\", \"false\"]\n      start_period: 30s\n",
	)
	.unwrap();

	engine.up(&file).await.unwrap();
	let result = engine.wait_services_healthy(&file, &[]).await;
	let _ = engine.down(&file).await;
	assert!(
		matches!(
			result,
			Err(podup::ComposeError::WaitServiceOutOfMemory { code: 137, .. })
		),
		"expected an out-of-memory wait error, got {result:?}"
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
