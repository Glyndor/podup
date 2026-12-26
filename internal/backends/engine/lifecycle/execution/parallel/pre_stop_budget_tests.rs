//! A `pre_stop` hook whose command never returns is abandoned at its deadline,
//! and the stop, restart or removal that follows it completes.

use crate::engine::fake_podman::{self, FakePodman};
use crate::engine::Engine;
use std::sync::{Arc, Mutex};

const COMPOSE: &str =
	"services:\n  web:\n    image: alpine:latest\n    pre_stop:\n      - command: sleep 600\n";
const LIVE: &str = r#"[{"Names":["/proj-web-1"],"State":"running","Labels":{"podup.service":"web","podup.config-hash":"h"}}]"#;

fn daemon() -> FakePodman {
	fake_podman::hook_never_returns(Arc::new(Mutex::new(LIVE.to_string())))
}

fn engine(fake: &FakePodman) -> Engine {
	Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir())
}

fn sent(fake: &FakePodman, needle: &str) -> bool {
	fake.requests
		.lock()
		.unwrap()
		.iter()
		.any(|r| r.contains(needle))
}

#[tokio::test]
async fn restart_completes_when_its_pre_stop_hook_never_returns() {
	tokio::time::pause();
	let fake = daemon();
	let file = crate::parse_str(COMPOSE).expect("parse");

	engine(&fake)
		.restart(&file, Some("web"))
		.await
		.expect("restart completes at its deadline");

	assert!(
		sent(&fake, "/containers/proj-web-1/restart"),
		"the restart is sent after the hook is abandoned"
	);
}

#[tokio::test]
async fn stop_completes_when_its_pre_stop_hook_never_returns() {
	tokio::time::pause();
	let fake = daemon();
	let file = crate::parse_str(COMPOSE).expect("parse");

	engine(&fake)
		.stop(&file, &[])
		.await
		.expect("stop completes at its deadline");

	assert!(
		sent(&fake, "/containers/proj-web-1/stop"),
		"the stop is sent after the hook is abandoned"
	);
}

#[tokio::test]
async fn down_completes_when_its_pre_stop_hook_never_returns() {
	tokio::time::pause();
	let fake = daemon();
	let file = crate::parse_str(COMPOSE).expect("parse");

	engine(&fake)
		.down(&file)
		.await
		.expect("down completes at its deadline");

	assert!(
		sent(&fake, "/containers/proj-web-1/stop"),
		"down stops the container after the hook is abandoned"
	);
}
