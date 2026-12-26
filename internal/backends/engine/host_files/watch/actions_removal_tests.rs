//! A host-side removal has to be mirrored in the container, and a removed
//! directory has to be removed with its subtree.
//!
//! `rm -f` refuses a directory ("Is a directory", exit 1), so a removed
//! subdirectory stayed inside the container and the action failed. The
//! removal of the rule's own target directory is still refused: that is the
//! entire mapped area, not an entry delete.

use std::collections::HashSet;
use std::path::Path;

use crate::engine::fake_podman;
use crate::engine::Engine;

use super::super::filtering::events::SyncOp;
use super::super::placement::{join_container_path, plan_remove_placement, RuleShape};

/// A fake that answers the exec round trip the removal runs through, and
/// records the argv it was asked to run.
fn fake_podman() -> fake_podman::FakePodman {
	fake_podman_exiting(0)
}

/// As [`fake_podman`], with every exec ending with `status`.
fn fake_podman_exiting(status: i64) -> fake_podman::FakePodman {
	let inspect = format!(r#"{{"ExitCode":{status}}}"#);
	fake_podman::start(move |method, target| {
		if method == "POST" && target.ends_with("/exec") {
			(200, r#"{"Id":"exec-1"}"#.to_string())
		} else if method == "POST" && target.ends_with("/start") {
			(200, String::new())
		} else if method == "GET" && target.contains("/exec/") {
			(200, inspect.clone())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	})
}

/// The argv of every exec the fake was asked to run.
fn exec_argvs(fake: &fake_podman::FakePodman) -> Vec<Vec<String>> {
	fake.bodies
		.lock()
		.unwrap()
		.iter()
		.filter_map(|body| {
			let value: serde_json::Value = serde_json::from_slice(body).ok()?;
			value
				.get("Cmd")
				.and_then(|cmd| serde_json::from_value(cmd.clone()).ok())
		})
		.collect()
}

/// The removal of a directory under a directory rule has to reach the
/// container as a recursive delete, or the directory stays there.
#[tokio::test]
async fn removing_a_directory_entry_issues_a_recursive_delete() {
	let dir = tempfile::tempdir().unwrap();
	let src = dir.path().join("src");
	std::fs::create_dir(&src).unwrap();
	// The entry is already gone from the host: that is what a removal
	// event means.
	let removed = src.join("modulo");

	let fake = fake_podman();
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), dir.path().to_path_buf());
	let mut ensured = HashSet::new();
	engine
		.dispatch_sync(
			"proj-web-1",
			&src,
			&removed,
			"/app/src",
			&mut ensured,
			&[],
			&src,
			RuleShape::Directory,
			Ok(SyncOp::Remove),
			None,
			&Default::default(),
		)
		.await
		.unwrap();

	let argvs = exec_argvs(&fake);
	assert_eq!(
		argvs.len(),
		1,
		"the removal has to run one command: {argvs:?}"
	);
	assert_eq!(
		argvs[0],
		vec!["rm", "-rf", "--", "/app/src/modulo"],
		"a removed directory has to be deleted with its subtree"
	);
}

/// The removal of the rule's own target directory is refused: it is the
/// whole mapped area, not an entry inside it.
#[tokio::test]
async fn removing_the_rule_target_directory_is_refused() {
	let dir = tempfile::tempdir().unwrap();
	let src = dir.path().join("src");
	std::fs::create_dir(&src).unwrap();

	let fake = fake_podman();
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), dir.path().to_path_buf());
	let mut ensured = HashSet::new();
	let error = engine
		.dispatch_sync(
			"proj-web-1",
			&src,
			&src,
			"/app/src",
			&mut ensured,
			&[],
			&src,
			RuleShape::Directory,
			Ok(SyncOp::Remove),
			None,
			&Default::default(),
		)
		.await
		.unwrap_err()
		.to_string();
	assert!(
		error.contains("refusing to remove the rule target directory"),
		"{error}"
	);
	assert!(
		exec_argvs(&fake).is_empty(),
		"nothing may be deleted in the container: {:?}",
		exec_argvs(&fake)
	);
}

/// The rule's shape is read when the session starts. A rule whose whole
/// root was deleted no longer looks like a directory on the host, and
/// reading the shape from the filesystem then let the removal of the rule's
/// own target through.
#[test]
fn a_removal_of_the_rule_root_is_refused_after_the_root_is_gone() {
	let root = Path::new("/proj/src");
	// The root is gone: `rule_shape` would now answer "single file", and
	// the placement would name the target itself.
	let placement = plan_remove_placement(RuleShape::Directory, root, root, "/app/src");
	assert_eq!(placement.dest_dir, "/app/src");
	assert_eq!(placement.entry_name, "");
	assert_eq!(
		join_container_path(&placement),
		placement.dest_dir,
		"the removal of the rule's own target directory resolves to the target"
	);
}

/// A recursive removal must not descend into an independent host bind,
/// including one outside the watched tree.
#[tokio::test]
async fn removing_a_directory_containing_a_mount_is_refused() {
	use super::super::writeback::EffectiveMount;

	let dir = tempfile::tempdir().unwrap();
	let src = dir.path().join("src");
	std::fs::create_dir(&src).unwrap();
	let removed = src.join("removed");
	let fake = fake_podman();
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), dir.path().to_path_buf());
	let mounts = vec![EffectiveMount {
		target: "/app/removed/./nested/".into(),
		bind_source: Some(dir.path().join("unwatched")),
		read_only: false,
		unresolved: None,
	}];
	let error = engine
		.dispatch_sync(
			"proj-web-1",
			&src,
			&removed,
			"/app",
			&mut HashSet::new(),
			&mounts,
			&src,
			RuleShape::Directory,
			Ok(SyncOp::Remove),
			None,
			&Default::default(),
		)
		.await
		.expect_err("a recursive delete must not reach a descendant mount");
	assert!(matches!(error, crate::error::ComposeError::Watch(_)));
	assert!(exec_argvs(&fake).is_empty());
}

/// A recursive delete under a directory rule reaches the mounts of the services
/// the watched service takes volumes from, so the removal of a directory that
/// one of those binds sits under is refused.
#[tokio::test]
async fn a_removal_reaching_a_volumes_from_mount_is_refused() {
	use super::super::filtering::writeback::effective_mounts_for;

	let dir = tempfile::tempdir().unwrap();
	let base = dir.path().canonicalize().unwrap();
	let src = base.join("src");
	std::fs::create_dir(&src).unwrap();
	std::fs::create_dir(base.join("uploads")).unwrap();
	let file = crate::parse_str(
		"services:\n  data:\n    image: alpine:latest\n    volumes:\n      - ./uploads:/app/uploads\n  web:\n    image: alpine:latest\n    volumes_from:\n      - data\n",
	)
	.unwrap();
	let mounts = effective_mounts_for(&file, "web", &base);
	let fake = fake_podman();
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), base.clone());
	let result = engine
		.dispatch_sync(
			"proj-web-1",
			&src,
			&src.join("uploads"),
			"/app",
			&mut HashSet::new(),
			&mounts,
			&src,
			RuleShape::Directory,
			Ok(SyncOp::Remove),
			None,
			&Default::default(),
		)
		.await;
	assert!(
		result.is_err(),
		"a recursive delete reached a mount inherited through volumes_from"
	);
	assert!(exec_argvs(&fake).is_empty(), "{:?}", exec_argvs(&fake));
}

/// A removal whose container path no inherited mount sits under still runs.
#[tokio::test]
async fn a_removal_under_volumes_from_without_a_mount_beneath_it_still_runs() {
	use super::super::filtering::writeback::effective_mounts_for;

	let dir = tempfile::tempdir().unwrap();
	let base = dir.path().canonicalize().unwrap();
	let src = base.join("src");
	std::fs::create_dir(&src).unwrap();
	std::fs::create_dir(base.join("uploads")).unwrap();
	let file = crate::parse_str(
		"services:\n  data:\n    image: alpine:latest\n    volumes:\n      - ./uploads:/app/uploads\n  web:\n    image: alpine:latest\n    volumes_from:\n      - data\n",
	)
	.unwrap();
	let mounts = effective_mounts_for(&file, "web", &base);
	let fake = fake_podman();
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), base.clone());
	engine
		.dispatch_sync(
			"proj-web-1",
			&src,
			&src.join("other"),
			"/app",
			&mut HashSet::new(),
			&mounts,
			&src,
			RuleShape::Directory,
			Ok(SyncOp::Remove),
			None,
			&Default::default(),
		)
		.await
		.unwrap();
	assert_eq!(
		exec_argvs(&fake),
		vec![vec!["rm", "-rf", "--", "/app/other"]]
	);
}

/// A volumes_from reference this file does not resolve, such as a container
/// outside the project, may bring a mount under the directory: the recursive
/// delete under it is refused.
#[tokio::test]
async fn a_removal_under_an_unresolved_volumes_from_reference_is_refused() {
	use super::super::filtering::writeback::effective_mounts_for;

	let dir = tempfile::tempdir().unwrap();
	let base = dir.path().canonicalize().unwrap();
	let src = base.join("src");
	std::fs::create_dir(&src).unwrap();
	let file = crate::parse_str(
		"services:\n  web:\n    image: alpine:latest\n    volumes_from:\n      - container:other\n",
	)
	.unwrap();
	let mounts = effective_mounts_for(&file, "web", &base);
	let fake = fake_podman();
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), base.clone());
	let result = engine
		.dispatch_sync(
			"proj-web-1",
			&src,
			&src.join("other"),
			"/app",
			&mut HashSet::new(),
			&mounts,
			&src,
			RuleShape::Directory,
			Ok(SyncOp::Remove),
			None,
			&Default::default(),
		)
		.await;
	assert!(
		result.is_err(),
		"a recursive delete ran under a volumes_from reference that is not resolved"
	);
	assert!(exec_argvs(&fake).is_empty(), "{:?}", exec_argvs(&fake));
}

#[tokio::test]
async fn a_sibling_mount_does_not_block_directory_removal() {
	use super::super::writeback::EffectiveMount;

	let dir = tempfile::tempdir().unwrap();
	let src = dir.path().join("src");
	std::fs::create_dir(&src).unwrap();
	let fake = fake_podman();
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), dir.path().to_path_buf());
	let mounts = vec![EffectiveMount {
		target: "/app/removed-other/nested".into(),
		bind_source: Some(dir.path().join("unwatched")),
		read_only: false,
		unresolved: None,
	}];
	engine
		.dispatch_sync(
			"proj-web-1",
			&src,
			&src.join("removed"),
			"/app",
			&mut HashSet::new(),
			&mounts,
			&src,
			RuleShape::Directory,
			Ok(SyncOp::Remove),
			None,
			&Default::default(),
		)
		.await
		.unwrap();
	assert_eq!(
		exec_argvs(&fake),
		vec![vec!["rm", "-rf", "--", "/app/removed"]]
	);
}

/// A removal whose `rm` exits with a status fails with that status, so the
/// caller keeps the path it had recorded and does not report the removal done.
#[tokio::test]
async fn a_denied_removal_reports_the_exit_status() {
	let dir = tempfile::tempdir().unwrap();
	let src = dir.path().join("src");
	std::fs::create_dir(&src).unwrap();
	let removed = src.join("modulo");
	let fake = fake_podman_exiting(1);
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), dir.path().to_path_buf());
	let error = engine
		.dispatch_sync(
			"proj-web-1",
			&src,
			&removed,
			"/app/src",
			&mut HashSet::new(),
			&[],
			&src,
			RuleShape::Directory,
			Ok(SyncOp::Remove),
			None,
			&Default::default(),
		)
		.await
		.expect_err("a removal that exits with status 1 was reported as done")
		.to_string();
	assert!(error.contains("exited with status 1"), "{error}");
}

/// A recursive delete under a service that takes volumes from a container
/// outside the file is refused as a removal that may reach an inherited mount.
#[tokio::test]
async fn a_removal_under_a_container_reference_is_refused_as_inherited() {
	use super::super::filtering::writeback::effective_mounts_for;

	let dir = tempfile::tempdir().unwrap();
	let base = dir.path().canonicalize().unwrap();
	let src = base.join("src");
	std::fs::create_dir(&src).unwrap();
	let file = crate::parse_str(
		"services:\n  web:\n    image: alpine:latest\n    volumes_from:\n      - container:other\n",
	)
	.unwrap();
	let mounts = effective_mounts_for(&file, "web", &base);
	let fake = fake_podman();
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), base.clone());
	let error = engine
		.dispatch_sync(
			"proj-web-1",
			&src,
			&src.join("uploads"),
			"/app",
			&mut HashSet::new(),
			&mounts,
			&src,
			RuleShape::Directory,
			Ok(SyncOp::Remove),
			None,
			&Default::default(),
		)
		.await
		.expect_err("a recursive delete under a container reference was not refused")
		.to_string();
	assert!(
		error.contains("may contain a mount inherited through volumes_from: container:other"),
		"{error}"
	);
	assert!(exec_argvs(&fake).is_empty(), "{:?}", exec_argvs(&fake));
}

/// The removal of a directory rule's root is refused when the target is the
/// container root, and when it is written with a slash at the end.
#[tokio::test]
async fn removing_the_root_of_a_rule_is_refused_for_any_spelling_of_the_target() {
	for target in ["/", "/app/src/"] {
		let dir = tempfile::tempdir().unwrap();
		// Gone from the host: the root itself was removed.
		let src = dir.path().join("src");
		let fake = fake_podman();
		let engine = Engine::with_base_dir(fake.client(), "proj".into(), dir.path().to_path_buf());
		let error = engine
			.dispatch_sync(
				"proj-web-1",
				&src,
				&src,
				target,
				&mut HashSet::new(),
				&[],
				&src,
				RuleShape::Directory,
				Ok(SyncOp::Remove),
				None,
				&Default::default(),
			)
			.await
			.expect_err("the removal of the rule's root was not refused")
			.to_string();
		assert!(
			error.contains("refusing to remove the rule target directory"),
			"{target}: {error}"
		);
		assert!(
			exec_argvs(&fake).is_empty(),
			"{target}: {:?}",
			exec_argvs(&fake)
		);
	}
}

/// A single-file rule whose file is gone removes that file only.
#[tokio::test]
async fn removing_the_file_of_a_single_file_rule_deletes_the_target_file() {
	let dir = tempfile::tempdir().unwrap();
	let file = dir.path().join("config.yaml");
	let fake = fake_podman();
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), dir.path().to_path_buf());
	engine
		.dispatch_sync(
			"proj-web-1",
			&file,
			&file,
			"/etc/app/config.yaml",
			&mut HashSet::new(),
			&[],
			&file,
			RuleShape::File,
			Ok(SyncOp::Remove),
			None,
			&Default::default(),
		)
		.await
		.unwrap();
	assert_eq!(
		exec_argvs(&fake),
		vec![vec!["rm", "-f", "--", "/etc/app/config.yaml"]]
	);
}

/// A removal whose container path is bind-mounted back onto the watched tree
/// runs nothing in the container: the file there is the host's.
#[tokio::test]
async fn a_removal_that_would_write_back_runs_nothing() {
	use super::super::writeback::EffectiveMount;

	let dir = tempfile::tempdir().unwrap();
	let src = dir.path().join("src");
	std::fs::create_dir(&src).unwrap();
	let fake = fake_podman();
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), dir.path().to_path_buf());
	let mounts = vec![EffectiveMount {
		target: "/app".into(),
		bind_source: Some(src.clone()),
		read_only: false,
		unresolved: None,
	}];
	engine
		.dispatch_sync(
			"proj-web-1",
			&src,
			&src.join("gone.txt"),
			"/app",
			&mut HashSet::new(),
			&mounts,
			&src,
			RuleShape::Directory,
			Ok(SyncOp::Remove),
			None,
			&Default::default(),
		)
		.await
		.unwrap();
	let requests = fake.requests.lock().unwrap().clone();
	assert!(requests.is_empty(), "{requests:?}");
}
