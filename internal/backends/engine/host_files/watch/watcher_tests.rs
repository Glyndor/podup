//! The watcher reports the entries of the watched tree and does not follow a
//! link to a directory outside it.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use notify::{RecommendedWatcher, RecursiveMode, Watcher};

use super::links::{finish, link_lines, linked_directories};
use super::{watch_targets, watcher_config, RuleShape};

/// Wait until an event names `path`, for at most `wait`.
fn event_names(
	rx: &mpsc::Receiver<notify::Result<notify::Event>>,
	path: &std::path::Path,
	wait: Duration,
) -> bool {
	let deadline = Instant::now() + wait;
	while let Some(left) = deadline.checked_duration_since(Instant::now()) {
		match rx.recv_timeout(left) {
			Ok(Ok(event)) if event.paths.iter().any(|p| p == path) => return true,
			Ok(_) => {}
			Err(_) => return false,
		}
	}
	false
}

/// The watch does not follow links: the watcher's configuration says so.
#[test]
fn the_watcher_does_not_follow_links() {
	assert!(!watcher_config().follow_symlinks());
}

/// A symlinked directory inside the tree is named by the startup warning, and
/// the real directory that holds it is searched without being named.
#[cfg(unix)]
#[test]
fn a_symlinked_directory_inside_the_tree_is_named() {
	let dir = tempfile::tempdir().unwrap();
	let base = dir.path().canonicalize().unwrap();
	let tree = base.join("tree");
	let outside = base.join("outside");
	fs::create_dir_all(tree.join("real")).unwrap();
	fs::create_dir(&outside).unwrap();
	std::os::unix::fs::symlink(&outside, tree.join("real").join("link")).unwrap();

	assert_eq!(
		linked_directories(&tree),
		vec![tree.join("real").join("link")]
	);
}

/// A file written under a symlinked directory is not reported through the
/// link, while a file written in the tree itself still is.
#[cfg(unix)]
#[test]
fn a_symlinked_directory_is_not_watched_through_the_link() {
	let dir = tempfile::tempdir().unwrap();
	let base = dir.path().canonicalize().unwrap();
	let tree = base.join("tree");
	let outside = base.join("outside");
	fs::create_dir(&tree).unwrap();
	fs::create_dir(&outside).unwrap();
	std::os::unix::fs::symlink(&outside, tree.join("link")).unwrap();

	let (tx, rx) = mpsc::channel();
	let mut watcher = RecommendedWatcher::new(
		move |res: notify::Result<notify::Event>| {
			let _ = tx.send(res);
		},
		watcher_config(),
	)
	.unwrap();
	watcher.watch(&tree, RecursiveMode::Recursive).unwrap();

	let own = tree.join("own.txt");
	fs::write(&own, b"own").unwrap();
	assert!(
		event_names(&rx, &own, Duration::from_secs(5)),
		"a file in the tree itself was not reported"
	);

	fs::write(outside.join("file.txt"), b"outside").unwrap();
	assert!(
		!event_names(
			&rx,
			&tree.join("link").join("file.txt"),
			Duration::from_secs(2)
		),
		"a change made through the link was reported"
	);
}

/// A directory rule and a single-file rule on a file of it need the same
/// directory: it is watched once, recursively, whichever rule comes first.
#[test]
fn a_path_two_rules_need_is_watched_once_and_recursively() {
	let tree = Path::new("/p/src");
	let file = Path::new("/p/src/config.yaml");
	let expected = vec![(PathBuf::from("/p/src"), RecursiveMode::Recursive)];
	assert_eq!(
		watch_targets([(tree, RuleShape::Directory), (file, RuleShape::File)]),
		expected
	);
	assert_eq!(
		watch_targets([(file, RuleShape::File), (tree, RuleShape::Directory)]),
		expected
	);
}

/// Files of one directory share its watch, and a nested directory keeps its own.
#[test]
fn distinct_directories_are_watched_apart() {
	assert_eq!(
		watch_targets([
			(Path::new("/p/src/a"), RuleShape::File),
			(Path::new("/p/src/b"), RuleShape::File),
			(Path::new("/p/src/sub/c"), RuleShape::File),
		]),
		vec![
			(PathBuf::from("/p/src"), RecursiveMode::NonRecursive),
			(PathBuf::from("/p/src/sub"), RecursiveMode::NonRecursive),
		]
	);
}

/// A watcher registered on the watches of `rules`, and the events it reports.
#[cfg(unix)]
fn watching(
	rules: &[(&Path, RuleShape)],
) -> (
	RecommendedWatcher,
	mpsc::Receiver<notify::Result<notify::Event>>,
) {
	let (tx, rx) = mpsc::channel();
	let mut watcher = RecommendedWatcher::new(
		move |res: notify::Result<notify::Event>| {
			let _ = tx.send(res);
		},
		watcher_config(),
	)
	.unwrap();
	for (target, mode) in watch_targets(rules.iter().copied()) {
		watcher.watch(&target, mode).unwrap();
	}
	(watcher, rx)
}

/// With a directory rule and a single-file rule on a file of it, a write in a
/// subdirectory is still reported.
#[cfg(unix)]
#[test]
fn a_file_rule_does_not_hide_the_subdirectories_of_a_directory_rule() {
	let dir = tempfile::tempdir().unwrap();
	let tree = dir.path().canonicalize().unwrap().join("tree");
	fs::create_dir_all(tree.join("sub")).unwrap();
	let file = tree.join("config.json");
	fs::write(&file, b"0").unwrap();

	let (_watcher, rx) = watching(&[
		(tree.as_path(), RuleShape::Directory),
		(file.as_path(), RuleShape::File),
	]);

	let deep = tree.join("sub").join("deep.txt");
	fs::write(&deep, b"x").unwrap();
	assert!(
		event_names(&rx, &deep, Duration::from_secs(5)),
		"a write in a subdirectory was not reported"
	);
}

/// A single-file rule in a subdirectory of a directory rule leaves that
/// subdirectory, and what is under it, watched in either order.
#[cfg(unix)]
#[test]
fn a_file_rule_in_a_subdirectory_keeps_the_directory_rule_working() {
	for file_first in [false, true] {
		let dir = tempfile::tempdir().unwrap();
		let tree = dir.path().canonicalize().unwrap().join("tree");
		let sub = tree.join("sub");
		fs::create_dir_all(sub.join("inner")).unwrap();
		let file = sub.join("config.json");
		fs::write(&file, b"0").unwrap();
		let mut rules = [
			(tree.as_path(), RuleShape::Directory),
			(file.as_path(), RuleShape::File),
		];
		if file_first {
			rules.reverse();
		}

		let (_watcher, rx) = watching(&rules);

		for written in [sub.join("other.txt"), sub.join("inner").join("deep.txt")] {
			fs::write(&written, b"x").unwrap();
			assert!(
				event_names(&rx, &written, Duration::from_secs(5)),
				"{} was not reported (file rule first: {file_first})",
				written.display()
			);
		}
	}
}

/// A link to a file in the tree is not named: the file is synced as a link, so
/// only a link to a directory is named by the startup warning.
#[cfg(unix)]
#[test]
fn a_symlink_to_a_file_is_not_named() {
	let dir = tempfile::tempdir().unwrap();
	let base = dir.path().canonicalize().unwrap();
	let tree = base.join("tree");
	let outside = base.join("outside");
	fs::create_dir(&tree).unwrap();
	fs::create_dir(&outside).unwrap();
	fs::write(outside.join("conf.yml"), b"a: 1\n").unwrap();
	std::os::unix::fs::symlink(outside.join("conf.yml"), tree.join("conf.yml")).unwrap();

	assert!(linked_directories(&tree).is_empty());
}

/// A scan that never ends (no sender ever answers) is given up on within the
/// wait, with one line that says so, and the session goes on.
#[tokio::test]
async fn a_scan_that_never_ends_is_given_up_on_within_the_wait() {
	let (_tx, rx) = tokio::sync::oneshot::channel::<Vec<PathBuf>>();
	let started = Instant::now();
	let deadline = tokio::time::Instant::now() + Duration::from_millis(50);
	let lines = link_lines(
		"web",
		Path::new("/srv/web"),
		async move { rx.await.map_err(|e| e.to_string()) },
		deadline,
	)
	.await;
	assert!(started.elapsed() < Duration::from_secs(1));
	assert_eq!(lines.len(), 1, "{lines:?}");
	assert!(
		lines[0].contains("could not be checked in time"),
		"{lines:?}"
	);
}

/// A scan that ends in time names its links, one line each.
#[cfg(unix)]
#[tokio::test]
async fn a_scan_that_ends_in_time_names_its_links() {
	let dir = tempfile::tempdir().unwrap();
	let base = dir.path().canonicalize().unwrap();
	let tree = base.join("tree");
	let outside = base.join("outside");
	fs::create_dir(&tree).unwrap();
	fs::create_dir(&outside).unwrap();
	std::os::unix::fs::symlink(&outside, tree.join("linked")).unwrap();
	let scan_root = tree.clone();
	let scan = tokio::task::spawn_blocking(move || linked_directories(&scan_root));
	let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
	let lines = link_lines("web", &tree, finish(scan), deadline).await;
	assert_eq!(lines.len(), 1, "{lines:?}");
	assert!(lines[0].starts_with("web: "), "{lines:?}");
	assert!(lines[0].contains("linked is a link"), "{lines:?}");
}

/// A rule whose root is a link to a folder is resolved to the real folder and
/// watched as a directory, so a file written inside it is reported.
#[cfg(unix)]
#[test]
fn a_rule_through_a_link_to_a_folder_reports_writes_inside_it() {
	let dir = tempfile::tempdir().unwrap();
	let base = dir.path().canonicalize().unwrap();
	let real = base.join("real");
	fs::create_dir(&real).unwrap();
	let link = base.join("rule_link");
	std::os::unix::fs::symlink(&real, &link).unwrap();

	let abs = crate::host_path::shown_path(&link);
	assert_eq!(abs, real);
	let shape = super::placement::rule_shape(&abs);
	assert!(matches!(shape, RuleShape::Directory));

	let (_watcher, rx) = watching(&[(abs.as_path(), shape)]);
	let written = real.join("new.txt");
	fs::write(&written, b"new").unwrap();
	assert!(
		event_names(&rx, &written, Duration::from_secs(5)),
		"a write inside the folder behind the rule was not reported"
	);
}
