//! A rule that watches one file keeps reporting it after the file is replaced
//! by a rename, which is how editors and atomic writers save it.

use std::fs;
use std::path::Path;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use notify::{Config, RecommendedWatcher, Watcher};

use super::{watch_target, RuleShape};

/// Wait until an event names `file`, for at most five seconds.
fn event_names(rx: &mpsc::Receiver<notify::Result<notify::Event>>, file: &Path) -> bool {
	let deadline = Instant::now() + Duration::from_secs(5);
	while let Some(left) = deadline.checked_duration_since(Instant::now()) {
		match rx.recv_timeout(left) {
			Ok(Ok(event)) if event.paths.iter().any(|p| p == file) => return true,
			Ok(_) => {}
			Err(_) => return false,
		}
	}
	false
}

/// Write `content` beside `file` and rename it over `file`, as an atomic save
/// does.
fn replace(dir: &Path, file: &Path, content: &[u8]) {
	let tmp = dir.join("save.tmp");
	fs::write(&tmp, content).unwrap();
	fs::rename(&tmp, file).unwrap();
}

#[test]
fn a_file_rule_reports_a_second_atomic_replacement() {
	let dir = tempfile::tempdir().unwrap();
	let dir_path = dir.path().canonicalize().unwrap();
	let file = dir_path.join("config.json");
	fs::write(&file, b"0").unwrap();

	let (tx, rx) = mpsc::channel();
	let mut watcher = RecommendedWatcher::new(
		move |res: notify::Result<notify::Event>| {
			let _ = tx.send(res);
		},
		Config::default(),
	)
	.unwrap();
	let (target, mode) = watch_target(&file, RuleShape::File);
	watcher.watch(&target, mode).unwrap();

	replace(&dir_path, &file, b"first");
	let _ = event_names(&rx, &file);
	// Let the first save settle, so that only the second one can answer.
	std::thread::sleep(Duration::from_millis(300));
	while rx.try_recv().is_ok() {}

	replace(&dir_path, &file, b"second");
	assert!(
		event_names(&rx, &file),
		"the second replacement of the file was not reported"
	);
}
