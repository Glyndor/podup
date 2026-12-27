//! The record of an upload holds what the archive carried, and an overflow
//! resync removes from each container what that container received and the
//! host no longer has, in bounded batches.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use crate::backends::engine::host_files::watch::overflow::overflow_tests::{
	answer, exec_argvs, listing_of,
};
use crate::backends::engine::host_files::watch::overflow::scaled_tests::scaled_file;
use crate::backends::engine::host_files::watch::RuleEntry;
use crate::engine::fake_podman::{self, FakePodman, FakeReply};
use crate::engine::Engine;

use super::events::{RM_BATCH_BYTES, RM_BATCH_PATHS};

/// A fake whose replica listing is `listing`, read at each request, and whose
/// archive PUT runs `on_put` after the whole archive was read and answers `put`.
fn fake_engine(
	listing: Arc<Mutex<String>>,
	on_put: impl Fn() + Send + Sync + 'static,
	put: fn() -> FakeReply,
) -> FakePodman {
	fake_podman::start_replying(move |method, target| {
		if method == "GET" && target.contains("/containers/json") {
			return FakeReply::Body(200, listing.lock().unwrap().clone());
		}
		if method == "PUT" {
			on_put();
			return put();
		}
		let (status, body) = answer(method, target);
		FakeReply::Body(status, body)
	})
}

fn accepted() -> FakeReply {
	FakeReply::Body(200, String::new())
}

fn lost() -> FakeReply {
	FakeReply::ClosedWithoutResponse
}

fn nothing() {}

/// The paths every removal `rm` of the fake was asked to remove.
fn removed_paths(fake: &FakePodman) -> Vec<String> {
	exec_argvs(fake)
		.into_iter()
		.filter(|argv| argv.first().map(String::as_str) == Some("rm"))
		.flat_map(|argv| argv.into_iter().skip_while(|arg| arg != "--").skip(1))
		.collect()
}

/// The number of removal `rm`s the fake was asked to run.
fn removal_count(fake: &FakePodman) -> usize {
	exec_argvs(fake)
		.iter()
		.filter(|argv| argv.first().map(String::as_str) == Some("rm"))
		.count()
}

/// The rules of a service `web` scaled to two, one replica of which runs, as a
/// session starts them, and the root directory they watch.
async fn session(
	dir: &Path,
	fake: &FakePodman,
	listing: &Mutex<String>,
) -> (Engine, Vec<RuleEntry>, PathBuf) {
	let src = dir.canonicalize().unwrap().join("src");
	fs::create_dir_all(&src).unwrap();
	*listing.lock().unwrap() = listing_of(&[("proj-web-1", "id-1")]);
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), dir.to_path_buf());
	let file = scaled_file();
	let rules = engine
		.per_replica(
			super::super::overflow::overflow_tests::rule(&src),
			&file.services["web"],
		)
		.await;
	(engine, rules, src)
}

/// The rules that have a running entry, which is how a change acts on them.
fn running(rules: &[RuleEntry]) -> Vec<RuleEntry> {
	rules.iter().filter(|rule| rule.running).cloned().collect()
}

/// A file in the archive that the host deletes before the record is written is
/// still removed from the container after the overflow.
#[tokio::test]
async fn a_file_packed_and_deleted_before_the_record_is_removed_from_the_container() {
	let dir = tempfile::tempdir().unwrap();
	let listing = Arc::new(Mutex::new(String::new()));
	let src = dir.path().canonicalize().unwrap().join("src");
	fs::create_dir_all(&src).unwrap();
	fs::write(src.join("gone.txt"), b"gone").unwrap();
	fs::write(src.join("kept.txt"), b"kept").unwrap();
	let gone = src.join("gone.txt");
	let fake = fake_engine(
		listing.clone(),
		move || {
			// The archive was read whole before this runs: gone.txt was packed.
			fs::remove_file(&gone).unwrap();
		},
		accepted,
	);
	*listing.lock().unwrap() = listing_of(&[("proj-web-1", "id-1")]);
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), dir.path().to_path_buf());
	let file = scaled_file();
	let rules = engine
		.per_replica(
			super::super::overflow::overflow_tests::rule(&src),
			&file.services["web"],
		)
		.await;
	let mut ensured = HashSet::new();
	engine
		.sync_all(&running(&rules), &mut ensured, "watch")
		.await;
	assert!(!src.join("gone.txt").exists());

	engine
		.recover_from_overflow(&AtomicBool::new(true), &rules, &mut ensured)
		.await;

	assert!(
		removed_paths(&fake).contains(&"/app/gone.txt".to_string()),
		"gone.txt stayed in the container: {:?}",
		removed_paths(&fake)
	);
}

/// An upload whose answer is lost may have landed, so its entries are recorded,
/// and a file deleted later is removed from the container.
#[tokio::test]
async fn an_upload_whose_answer_is_lost_is_recorded_and_its_deletion_mirrored() {
	let dir = tempfile::tempdir().unwrap();
	let listing = Arc::new(Mutex::new(String::new()));
	let fake = fake_engine(listing.clone(), nothing, lost);
	let (engine, rules, src) = session(dir.path(), &fake, &listing).await;
	fs::write(src.join("a.txt"), b"a").unwrap();
	let mut ensured = HashSet::new();

	let failed = engine
		.sync_all(&running(&rules), &mut ensured, "watch")
		.await;
	assert!(!failed.is_empty(), "the lost answer was not reported");
	fs::remove_file(src.join("a.txt")).unwrap();

	engine
		.recover_from_overflow(&AtomicBool::new(true), &rules, &mut ensured)
		.await;

	assert!(
		removed_paths(&fake).contains(&"/app/a.txt".to_string()),
		"{:?}",
		removed_paths(&fake)
	);
}

/// A burst of hundreds of files, created and deleted, ends with no path left in
/// the container, in a few removals.
#[tokio::test]
async fn a_burst_of_hundreds_of_uploaded_files_ends_with_none_left() {
	let dir = tempfile::tempdir().unwrap();
	let listing = Arc::new(Mutex::new(String::new()));
	let fake = fake_engine(listing.clone(), nothing, accepted);
	let (engine, rules, src) = session(dir.path(), &fake, &listing).await;
	let names: Vec<String> = (0..300).map(|i| format!("f{i:03}.txt")).collect();
	for name in &names {
		fs::write(src.join(name), b"x").unwrap();
	}
	let mut ensured = HashSet::new();
	engine
		.sync_all(&running(&rules), &mut ensured, "watch")
		.await;
	for name in &names {
		fs::remove_file(src.join(name)).unwrap();
	}

	engine
		.recover_from_overflow(&AtomicBool::new(true), &rules, &mut ensured)
		.await;

	let removed: HashSet<String> = removed_paths(&fake).into_iter().collect();
	let expected: HashSet<String> = names.iter().map(|name| format!("/app/{name}")).collect();
	assert_eq!(removed, expected, "paths left in the container");
	assert!(
		removal_count(&fake) <= 3,
		"{} removals",
		removal_count(&fake)
	);
	let left = running(&rules)[0].uploads.lock().unwrap().snapshot();
	assert!(left.is_empty(), "the record still holds {left:?}");
}

/// A file that came back on the host before the resync is kept in the container.
#[tokio::test]
async fn a_path_that_came_back_on_the_host_is_not_removed() {
	let dir = tempfile::tempdir().unwrap();
	let listing = Arc::new(Mutex::new(String::new()));
	let fake = fake_engine(listing.clone(), nothing, accepted);
	let (engine, rules, src) = session(dir.path(), &fake, &listing).await;
	fs::write(src.join("a.txt"), b"a").unwrap();
	let mut ensured = HashSet::new();
	engine
		.sync_all(&running(&rules), &mut ensured, "watch")
		.await;
	fs::remove_file(src.join("a.txt")).unwrap();
	fs::write(src.join("a.txt"), b"back").unwrap();

	engine
		.recover_from_overflow(&AtomicBool::new(true), &rules, &mut ensured)
		.await;

	assert!(
		!removed_paths(&fake).contains(&"/app/a.txt".to_string()),
		"a file the host has again was removed: {:?}",
		removed_paths(&fake)
	);
}

/// Names with a space, a newline, a leading dash, a quote and `$(...)` reach the
/// removal as one argument each, and no removal carries more than the bounds.
#[tokio::test]
async fn removals_respect_the_bounds_and_keep_names_literal() {
	let dir = tempfile::tempdir().unwrap();
	let listing = Arc::new(Mutex::new(String::new()));
	let fake = fake_engine(listing.clone(), nothing, accepted);
	let (engine, rules, src) = session(dir.path(), &fake, &listing).await;
	let mut names: Vec<String> = [
		"a b.txt",
		"line\nbreak.txt",
		"-dash.txt",
		"it's.txt",
		"$(id).txt",
	]
	.iter()
	.map(|name| name.to_string())
	.collect();
	names.extend((0..200).map(|i| format!("{}-{i:03}.txt", "x".repeat(100))));
	for name in &names {
		fs::write(src.join(name), b"x").unwrap();
	}
	let mut ensured = HashSet::new();
	engine
		.sync_all(&running(&rules), &mut ensured, "watch")
		.await;
	for name in &names {
		fs::remove_file(src.join(name)).unwrap();
	}

	engine
		.recover_from_overflow(&AtomicBool::new(true), &rules, &mut ensured)
		.await;

	let removed = removed_paths(&fake);
	for name in [
		"a b.txt",
		"line\nbreak.txt",
		"-dash.txt",
		"it's.txt",
		"$(id).txt",
	] {
		assert!(
			removed.contains(&format!("/app/{name}")),
			"{name:?} was not removed as one argument: {removed:?}"
		);
	}
	assert_eq!(removed.len(), names.len(), "{removed:?}");
	let mut bytes_per_removal = Vec::new();
	for argv in exec_argvs(&fake) {
		if argv.first().map(String::as_str) != Some("rm") {
			continue;
		}
		let paths: Vec<&String> = argv.iter().skip_while(|arg| *arg != "--").skip(1).collect();
		assert!(
			paths.len() <= RM_BATCH_PATHS,
			"{} paths in one rm",
			paths.len()
		);
		let bytes: usize = paths.iter().map(|path| path.len()).sum();
		assert!(bytes <= RM_BATCH_BYTES, "{bytes} bytes in one rm");
		bytes_per_removal.push(paths.len());
	}
	assert!(bytes_per_removal.len() > 1, "the removals were not batched");
}

/// When a batch is refused, each of its paths is tried alone once, so one
/// refusal does not hold the others.
#[tokio::test]
async fn a_refused_batch_is_tried_path_by_path_once() {
	let dir = tempfile::tempdir().unwrap();
	let listing = Arc::new(Mutex::new(String::new()));
	let src = dir.path().canonicalize().unwrap().join("src");
	fs::create_dir_all(&src).unwrap();
	*listing.lock().unwrap() = listing_of(&[("proj-web-1", "id-1")]);
	let armed = Arc::new(AtomicBool::new(false));
	let refused = Arc::new(AtomicBool::new(false));
	let (armed_for_fake, refused_for_fake, listing_for_fake) =
		(armed.clone(), refused.clone(), listing.clone());
	let fake = fake_podman::start_replying(move |method, target| {
		if method == "GET" && target.contains("/containers/json") {
			return FakeReply::Body(200, listing_for_fake.lock().unwrap().clone());
		}
		if method == "POST" && target.ends_with("/exec") {
			let first_after_arming = armed_for_fake.load(Ordering::SeqCst)
				&& !refused_for_fake.swap(true, Ordering::SeqCst);
			let id = if first_after_arming {
				"refused"
			} else {
				"exec-1"
			};
			return FakeReply::Body(200, format!(r#"{{"Id":"{id}"}}"#));
		}
		if method == "GET" && target.contains("/exec/refused") {
			return FakeReply::Body(200, r#"{"ExitCode":1}"#.to_string());
		}
		if method == "PUT" {
			return accepted();
		}
		let (status, body) = answer(method, target);
		FakeReply::Body(status, body)
	});
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), dir.path().to_path_buf());
	let file = scaled_file();
	let rules = engine
		.per_replica(
			super::super::overflow::overflow_tests::rule(&src),
			&file.services["web"],
		)
		.await;
	let names = ["x0.txt", "x1.txt", "x2.txt", "x3.txt"];
	for name in names {
		fs::write(src.join(name), b"x").unwrap();
	}
	let mut ensured = HashSet::new();
	engine
		.sync_all(&running(&rules), &mut ensured, "watch")
		.await;
	for name in names {
		fs::remove_file(src.join(name)).unwrap();
	}
	armed.store(true, Ordering::SeqCst);

	engine
		.recover_from_overflow(&AtomicBool::new(true), &rules, &mut ensured)
		.await;

	let single: Vec<String> = exec_argvs(&fake)
		.into_iter()
		.filter(|argv| argv.first().map(String::as_str) == Some("rm") && argv.len() == 4)
		.map(|argv| argv[3].clone())
		.collect();
	for name in names {
		let path = format!("/app/{name}");
		assert_eq!(
			single.iter().filter(|p| **p == path).count(),
			1,
			"{path} was not tried alone exactly once: {single:?}"
		);
	}
	let _: &Path = &src;
}

/// Each target is a named volume mounted in the container: its mount point is
/// refused as a removal, and the files under it are not.
fn with_named_volumes(rules: &mut [RuleEntry], targets: &[&str]) {
	let mounts: Vec<super::writeback::EffectiveMount> = targets
		.iter()
		.map(|target| super::writeback::EffectiveMount {
			target: target.to_string(),
			bind_source: None,
			read_only: false,
			unresolved: None,
		})
		.collect();
	for rule in rules {
		rule.mounts = Arc::new(mounts.clone());
	}
}

/// The paths of the record of the running entry.
fn remembered(rules: &[RuleEntry]) -> Vec<PathBuf> {
	running(rules)[0].uploads.lock().unwrap().snapshot()
}

/// A directory that holds a named volume is refused as a whole, but the files
/// it holds are removed from the container: only the mount point stays.
#[tokio::test]
async fn files_under_a_refused_mount_point_are_removed_and_the_mount_point_stays() {
	let dir = tempfile::tempdir().unwrap();
	let listing = Arc::new(Mutex::new(String::new()));
	let fake = fake_engine(listing.clone(), nothing, accepted);
	let (engine, mut rules, src) = session(dir.path(), &fake, &listing).await;
	with_named_volumes(&mut rules, &["/app/cache"]);
	fs::create_dir_all(src.join("cache")).unwrap();
	fs::write(src.join("cache").join("a.txt"), b"a").unwrap();
	let mut ensured = HashSet::new();
	engine
		.sync_all(&running(&rules), &mut ensured, "watch")
		.await;
	fs::remove_dir_all(src.join("cache")).unwrap();

	engine
		.recover_from_overflow(&AtomicBool::new(true), &rules, &mut ensured)
		.await;

	let removed = removed_paths(&fake);
	assert!(
		removed.contains(&"/app/cache/a.txt".to_string()),
		"a.txt under the mount stayed in the container: {removed:?}"
	);
	assert!(!removed.contains(&"/app/cache".to_string()), "{removed:?}");
	assert!(
		!remembered(&rules).contains(&src.join("cache")),
		"the refused mount point is still remembered: {:?}",
		remembered(&rules)
	);
}

/// Two mounts, one inside the other: the files under the inner one and under the
/// outer one are removed, and neither mount point is.
#[tokio::test]
async fn two_levels_of_mounts_leave_only_the_mount_points() {
	let dir = tempfile::tempdir().unwrap();
	let listing = Arc::new(Mutex::new(String::new()));
	let fake = fake_engine(listing.clone(), nothing, accepted);
	let (engine, mut rules, src) = session(dir.path(), &fake, &listing).await;
	with_named_volumes(&mut rules, &["/app/cache", "/app/cache/sub"]);
	fs::create_dir_all(src.join("cache").join("sub")).unwrap();
	fs::write(src.join("cache").join("sub").join("x.txt"), b"x").unwrap();
	fs::write(src.join("cache").join("y.txt"), b"y").unwrap();
	let mut ensured = HashSet::new();
	engine
		.sync_all(&running(&rules), &mut ensured, "watch")
		.await;
	fs::remove_dir_all(src.join("cache")).unwrap();

	engine
		.recover_from_overflow(&AtomicBool::new(true), &rules, &mut ensured)
		.await;

	let removed: HashSet<String> = removed_paths(&fake).into_iter().collect();
	let expected: HashSet<String> = ["/app/cache/sub/x.txt", "/app/cache/y.txt"]
		.iter()
		.map(|path| path.to_string())
		.collect();
	assert_eq!(
		removed, expected,
		"mount points or other files were handled wrongly"
	);
}

/// A refused directory with many files under it: every file is removed, in the
/// same batches as any other removal, so no `rm` exceeds the bounds.
#[tokio::test]
async fn a_refused_directory_with_many_descendants_stays_within_the_batch_bounds() {
	let dir = tempfile::tempdir().unwrap();
	let listing = Arc::new(Mutex::new(String::new()));
	let fake = fake_engine(listing.clone(), nothing, accepted);
	let (engine, mut rules, src) = session(dir.path(), &fake, &listing).await;
	with_named_volumes(&mut rules, &["/app/cache"]);
	fs::create_dir_all(src.join("cache")).unwrap();
	let names: Vec<String> = (0..300)
		.map(|i| format!("cache/{}-{i:03}.txt", "y".repeat(60)))
		.collect();
	for name in &names {
		fs::write(src.join(name), b"y").unwrap();
	}
	let mut ensured = HashSet::new();
	engine
		.sync_all(&running(&rules), &mut ensured, "watch")
		.await;
	fs::remove_dir_all(src.join("cache")).unwrap();

	engine
		.recover_from_overflow(&AtomicBool::new(true), &rules, &mut ensured)
		.await;

	let removed: HashSet<String> = removed_paths(&fake).into_iter().collect();
	let expected: HashSet<String> = names.iter().map(|name| format!("/app/{name}")).collect();
	assert_eq!(removed, expected, "files left in the container");
	for argv in exec_argvs(&fake) {
		if argv.first().map(String::as_str) != Some("rm") {
			continue;
		}
		let paths: Vec<&String> = argv.iter().skip_while(|arg| *arg != "--").skip(1).collect();
		assert!(
			paths.len() <= RM_BATCH_PATHS,
			"{} paths in one rm",
			paths.len()
		);
		let bytes: usize = paths.iter().map(|path| path.len()).sum();
		assert!(bytes <= RM_BATCH_BYTES, "{bytes} bytes in one rm");
	}
}
