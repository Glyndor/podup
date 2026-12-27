//! A standalone `watch` takes the project lock around each action that restarts
//! or recreates a container, and waits for it without blocking the executor.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use crate::compose::types::{WatchAction, WatchRule};
use crate::engine::fake_podman;
use crate::engine::Engine;

use super::{RuleEntry, RuleShape};

fn fake() -> fake_podman::FakePodman {
	fake_podman::start(|method, target| {
		if method == "POST" && target.contains("/restart") {
			(200, String::new())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	})
}

fn restarts(fake: &fake_podman::FakePodman) -> usize {
	fake.requests
		.lock()
		.unwrap()
		.iter()
		.filter(|r| r.contains("/restart"))
		.count()
}

/// A restart rule over `root` for the one container of `web`.
fn restart_entry(root: &std::path::Path) -> RuleEntry {
	RuleEntry {
		running: true,
		service_name: "web".into(),
		container_name: "proj-web-1".into(),
		rule: WatchRule {
			path: "./src".into(),
			action: WatchAction::Restart,
			..Default::default()
		},
		abs_path: root.to_path_buf(),
		build_context_abs: None,
		build_context_patterns: Vec::new(),
		mounts: Arc::new(Vec::new()),
		shape: RuleShape::Directory,
		uploads: Default::default(),
		refused_removals: Default::default(),
	}
}

/// A private `XDG_RUNTIME_DIR` for the lock file, as the staging base requires.
fn private_runtime_dir(base: &std::path::Path) -> std::path::PathBuf {
	use std::os::unix::fs::PermissionsExt;
	let dir = base.join("runtime");
	std::fs::create_dir(&dir).unwrap();
	std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
	dir
}

/// A single-threaded runtime for a test body that runs with `XDG_RUNTIME_DIR`
/// set around it. The fake engine is created on it, since its socket needs a
/// reactor.
fn test_runtime() -> tokio::runtime::Runtime {
	tokio::runtime::Builder::new_current_thread()
		.enable_all()
		.build()
		.expect("test runtime")
}

/// The restart waits while another holder has the lock, and the executor keeps
/// running meanwhile: the holder is released by a task of the same runtime.
#[cfg(unix)]
#[test]
fn a_standalone_restart_waits_for_the_project_lock_without_blocking_the_executor() {
	let dir = tempfile::tempdir().unwrap();
	let base = dir.path().canonicalize().unwrap();
	let runtime_dir = private_runtime_dir(&base);
	let project = format!("podup-watch-lock-{}", std::process::id());
	let rt = test_runtime();
	temp_env::with_var("XDG_RUNTIME_DIR", Some(runtime_dir.as_path()), || {
		rt.block_on(async {
			let fake = fake();
			let engine = Engine::with_base_dir(fake.client(), project, base.clone());
			let file = crate::parse_str("services:\n  web:\n    image: alpine:latest\n").unwrap();
			let entry = restart_entry(&base.join("src"));
			let path = base.join("src").join("a.txt");
			let mut ensured = HashSet::new();
			// Another holder of the project lock: a `down` run in another terminal.
			let held = engine.lock_project().unwrap();
			let action = engine.dispatch_action(&file, &path, &entry, &mut ensured, true);
			let release = async {
				tokio::time::sleep(Duration::from_millis(300)).await;
				assert_eq!(
					restarts(&fake),
					0,
					"the restart reached the container while another holder had the project lock"
				);
				drop(held);
			};
			let joined = tokio::time::timeout(Duration::from_secs(20), async {
				tokio::join!(action, release)
			})
			.await
			.expect("the restart did not finish once the lock was free");
			joined.0.unwrap();
			assert_eq!(
				restarts(&fake),
				1,
				"the restart did not run once the lock was free"
			);
		})
	});
}

/// A session that holds the lock already does not take it again for its
/// actions, which would wait on itself.
#[cfg(unix)]
#[test]
fn an_action_of_a_session_that_holds_the_lock_does_not_take_it_again() {
	let dir = tempfile::tempdir().unwrap();
	let base = dir.path().canonicalize().unwrap();
	let runtime_dir = private_runtime_dir(&base);
	let project = format!("podup-watch-held-{}", std::process::id());
	let rt = test_runtime();
	temp_env::with_var("XDG_RUNTIME_DIR", Some(runtime_dir.as_path()), || {
		rt.block_on(async {
			let fake = fake();
			let engine = Engine::with_base_dir(fake.client(), project, base.clone());
			let file = crate::parse_str("services:\n  web:\n    image: alpine:latest\n").unwrap();
			let entry = restart_entry(&base.join("src"));
			let path = base.join("src").join("a.txt");
			let mut ensured = HashSet::new();
			let held = engine.lock_project().unwrap();
			engine
				.dispatch_action(&file, &path, &entry, &mut ensured, false)
				.await
				.unwrap();
			drop(held);
			assert_eq!(restarts(&fake), 1);
		})
	});
}

/// When the lock cannot be taken, because the runtime directory is not private,
/// the restart runs without it, so the watch keeps reacting to changes.
#[cfg(unix)]
#[test]
fn an_action_runs_without_the_lock_when_the_lock_cannot_be_taken() {
	use std::os::unix::fs::PermissionsExt;
	let dir = tempfile::tempdir().unwrap();
	let base = dir.path().canonicalize().unwrap();
	let runtime_dir = base.join("runtime");
	std::fs::create_dir(&runtime_dir).unwrap();
	std::fs::set_permissions(&runtime_dir, std::fs::Permissions::from_mode(0o755)).unwrap();
	let project = format!("podup-watch-open-{}", std::process::id());
	let rt = test_runtime();
	temp_env::with_var("XDG_RUNTIME_DIR", Some(runtime_dir.as_path()), || {
		rt.block_on(async {
			let fake = fake();
			let engine = Engine::with_base_dir(fake.client(), project, base.clone());
			let file = crate::parse_str("services:\n  web:\n    image: alpine:latest\n").unwrap();
			let entry = restart_entry(&base.join("src"));
			let path = base.join("src").join("a.txt");
			let mut ensured = HashSet::new();
			engine
				.dispatch_action(&file, &path, &entry, &mut ensured, true)
				.await
				.expect("the action failed when only the lock was unavailable");
			assert_eq!(
				restarts(&fake),
				1,
				"the restart did not run without the lock"
			);
		})
	});
}

/// A fake that takes the archive upload and the exec round trips of a sync.
fn sync_fake() -> fake_podman::FakePodman {
	fake_podman::start(|method, target| {
		if method == "PUT" {
			(200, String::new())
		} else if method == "POST" && target.ends_with("/exec") {
			(200, r#"{"Id":"exec-1"}"#.to_string())
		} else if method == "POST" && target.ends_with("/start") {
			(200, String::new())
		} else if method == "GET" && target.contains("/exec/") {
			(200, r#"{"ExitCode":0}"#.to_string())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	})
}

/// A sync takes no project lock of its own: while another holder has the lock,
/// the upload is sent at once and the action does not wait.
#[cfg(unix)]
#[test]
fn a_sync_does_not_wait_for_the_project_lock() {
	let dir = tempfile::tempdir().unwrap();
	let base = dir.path().canonicalize().unwrap();
	let runtime_dir = private_runtime_dir(&base);
	let src = base.join("src");
	std::fs::create_dir(&src).unwrap();
	let path = src.join("a.txt");
	std::fs::write(&path, b"text").unwrap();
	let project = format!("podup-watch-sync-{}", std::process::id());
	let rt = test_runtime();
	temp_env::with_var("XDG_RUNTIME_DIR", Some(runtime_dir.as_path()), || {
		rt.block_on(async {
			let fake = sync_fake();
			let engine = Engine::with_base_dir(fake.client(), project, base.clone());
			let file = crate::parse_str("services:\n  web:\n    image: alpine:latest\n").unwrap();
			let mut entry = restart_entry(&src);
			entry.rule.action = WatchAction::Sync;
			entry.rule.target = Some("/app".to_string());
			let mut ensured = HashSet::new();
			// Another holder of the project lock, which the sync must not wait for.
			let held = engine.lock_project().unwrap();
			tokio::time::timeout(
				Duration::from_secs(20),
				engine.dispatch_action(&file, &path, &entry, &mut ensured, true),
			)
			.await
			.expect("the sync waited for the project lock")
			.expect("the sync failed");
			let puts = fake
				.requests
				.lock()
				.unwrap()
				.iter()
				.filter(|r| r.starts_with("PUT "))
				.count();
			drop(held);
			assert_eq!(puts, 1, "the upload was not sent while the lock was held");
		})
	});
}
