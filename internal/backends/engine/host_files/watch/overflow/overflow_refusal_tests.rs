//! A refused removal is remembered until the path comes back: an overflow that
//! finds the path on the host uploads it and forgets the refusal, so a later
//! deletion of the same path is removed from the container.

use std::collections::HashSet;
use std::fs;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use crate::engine::fake_podman;
use crate::engine::Engine;

use super::overflow_tests::{exec_argvs, fake_with_failing_exec, rule};

/// A refusal is forgotten once the path is back on the host and an overflow
/// uploads it, so a later deletion of the same path is removed.
#[tokio::test]
async fn a_refusal_is_forgotten_when_an_overflow_uploads_the_path() {
	let dir = tempfile::tempdir().unwrap();
	let src = dir.path().canonicalize().unwrap().join("src");
	fs::create_dir(&src).unwrap();
	fs::write(src.join("old.py"), b"print(1)").unwrap();
	let fake = fake_with_failing_exec();
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), dir.path().to_path_buf());
	let rules = vec![rule(&src)];
	let mut ensured = HashSet::new();
	engine.sync_all(&rules, &mut ensured, "initial sync").await;

	fs::remove_file(src.join("old.py")).unwrap();
	let first = AtomicBool::new(true);
	engine
		.recover_from_overflow(&first, &rules, &mut ensured)
		.await;

	fs::write(src.join("old.py"), b"print(2)").unwrap();
	let second = AtomicBool::new(true);
	engine
		.recover_from_overflow(&second, &rules, &mut ensured)
		.await;

	fs::remove_file(src.join("old.py")).unwrap();
	let third = AtomicBool::new(true);
	engine
		.recover_from_overflow(&third, &rules, &mut ensured)
		.await;
	let removals = exec_argvs(&fake)
		.into_iter()
		.filter(|argv| argv.first().map(String::as_str) == Some("rm"))
		.count();
	// The first overflow's `rm` is refused; the third overflow tries again, because
	// the second one found the path on the host and forgot the refusal.
	assert_eq!(
		removals, 2,
		"the deletion after the upload was not removed from the container"
	);
}

/// The file comes back on the host while an overflow awaits the replica
/// listing, so the resync that follows uploads it. The fake writes the file
/// when the armed listing is requested, before it answers.
#[tokio::test]
async fn a_refusal_is_forgotten_when_the_upload_lands_during_the_listing() {
	let dir = tempfile::tempdir().unwrap();
	let src = dir.path().canonicalize().unwrap().join("src");
	fs::create_dir(&src).unwrap();
	fs::write(src.join("old.py"), b"print(1)").unwrap();
	let armed = Arc::new(AtomicBool::new(false));
	let (writer, flag) = (src.clone(), armed.clone());
	let fake = fake_podman::start(move |method, target| {
		if method == "GET" && target.contains("/containers/json") {
			if flag.swap(false, Ordering::SeqCst) {
				fs::write(writer.join("old.py"), b"print(2)").unwrap();
			}
			(404, r#"{"message":"not found"}"#.to_string())
		} else if method == "PUT" {
			(200, String::new())
		} else if method == "POST" && target.ends_with("/exec") {
			(200, r#"{"Id":"exec-1"}"#.to_string())
		} else if method == "POST" && target.ends_with("/start") {
			(200, String::new())
		} else if method == "GET" && target.contains("/exec/") {
			(200, r#"{"ExitCode":1}"#.to_string())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), dir.path().to_path_buf());
	let rules = vec![rule(&src)];
	let mut ensured = HashSet::new();
	engine.sync_all(&rules, &mut ensured, "initial sync").await;

	// The first overflow's `rm` is refused, which leaves a refusal for old.py.
	fs::remove_file(src.join("old.py")).unwrap();
	let first = AtomicBool::new(true);
	engine
		.recover_from_overflow(&first, &rules, &mut ensured)
		.await;

	// The second overflow's listing brings old.py back before the resync uploads it.
	armed.store(true, Ordering::SeqCst);
	let second = AtomicBool::new(true);
	engine
		.recover_from_overflow(&second, &rules, &mut ensured)
		.await;

	fs::remove_file(src.join("old.py")).unwrap();
	let third = AtomicBool::new(true);
	engine
		.recover_from_overflow(&third, &rules, &mut ensured)
		.await;
	let removals = exec_argvs(&fake)
		.into_iter()
		.filter(|argv| argv.first().map(String::as_str) == Some("rm"))
		.count();
	assert_eq!(
		removals, 2,
		"the deletion after the upload that landed during the listing was not removed"
	);
}
