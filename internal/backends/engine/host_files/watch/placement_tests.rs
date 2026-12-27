use super::{
	container_rel, is_dispatch_event, join_container_path, mark_dir_ensured, mkdir_p_argv,
	normalise_container_path, plan_remove_placement, plan_sync_placement, reached_without_links,
	read_only_target_warning, rule_shape, target_is_on_a_mount, validate_sync_target, RuleShape,
};
use crate::compose::types::{Service, WatchAction, WatchRule};
use std::collections::HashSet;
use std::fs;
use std::path::Path;
use tempfile::tempdir;

fn rule(action: WatchAction, target: Option<&str>) -> WatchRule {
	WatchRule {
		path: "src".into(),
		action,
		target: target.map(str::to_string),
		..Default::default()
	}
}

#[test]
fn dispatch_event_filters_access_and_other() {
	use notify::event::{AccessKind, CreateKind, ModifyKind, RemoveKind};
	use notify::EventKind;
	assert!(is_dispatch_event(&EventKind::Create(CreateKind::File)));
	assert!(is_dispatch_event(&EventKind::Modify(ModifyKind::Any)));
	assert!(is_dispatch_event(&EventKind::Remove(RemoveKind::File)));
	// Access (read/open) and Other/Any must not trigger a sync.
	assert!(!is_dispatch_event(&EventKind::Access(AccessKind::Open(
		notify::event::AccessMode::Read
	))));
	assert!(!is_dispatch_event(&EventKind::Access(AccessKind::Any)));
	assert!(!is_dispatch_event(&EventKind::Other));
	assert!(!is_dispatch_event(&EventKind::Any));
}

#[test]
fn validate_sync_target_rejects_targetless_sync() {
	assert!(validate_sync_target(&rule(WatchAction::Sync, None)).is_err());
	assert!(validate_sync_target(&rule(WatchAction::SyncAndRestart, None)).is_err());
	assert!(validate_sync_target(&rule(WatchAction::SyncAndExec, None)).is_err());
}

#[test]
fn validate_sync_target_accepts_target_and_whole_container_actions() {
	assert!(validate_sync_target(&rule(WatchAction::Sync, Some("/app"))).is_ok());
	// rebuild/restart need no target.
	assert!(validate_sync_target(&rule(WatchAction::Rebuild, None)).is_ok());
	assert!(validate_sync_target(&rule(WatchAction::Restart, None)).is_ok());
}

#[test]
fn mkdir_argv_terminates_options_for_leading_dash_target() {
	// A target beginning with `-` must be passed as a path, not a flag.
	assert_eq!(mkdir_p_argv("-m0777"), vec!["mkdir", "-p", "--", "-m0777"]);
	assert_eq!(mkdir_p_argv("/app"), vec!["mkdir", "-p", "--", "/app"]);
}

#[test]
fn mark_dir_ensured_only_first_time_per_target() {
	let mut ensured: HashSet<(String, String)> = HashSet::new();
	// First time for a (container, dest) returns true (issue the mkdir)...
	assert!(mark_dir_ensured(&mut ensured, "c1", "/app"));
	// ...and subsequent calls for the same pair return false (skip it).
	assert!(!mark_dir_ensured(&mut ensured, "c1", "/app"));
	// A different container or dest is ensured independently.
	assert!(mark_dir_ensured(&mut ensured, "c2", "/app"));
	assert!(mark_dir_ensured(&mut ensured, "c1", "/other"));
}

#[test]
fn placement_directory_rule_preserves_subpath() {
	// A directory rule: a change to <root>/sub/b.txt must keep the `sub/`
	// subpath under the target directory.
	let dir = tempdir().unwrap();
	fs::create_dir(dir.path().join("sub")).unwrap();
	let changed = dir.path().join("sub/b.txt");
	fs::write(&changed, b"b").unwrap();

	let p = plan_sync_placement(dir.path(), &changed, "/app");
	assert_eq!(p.entry_name, "sub/b.txt");
	assert_eq!(p.dest_dir, "/app");
}

#[test]
fn placement_directory_rule_trailing_slash_target() {
	let dir = tempdir().unwrap();
	let changed = dir.path().join("a.txt");
	fs::write(&changed, b"a").unwrap();

	let p = plan_sync_placement(dir.path(), &changed, "/app/");
	assert_eq!(p.entry_name, "a.txt");
	assert_eq!(p.dest_dir, "/app");
}

#[test]
fn placement_single_file_rule_honours_renaming_target() {
	// A single-file rule whose target renames the file must store the entry
	// under the target basename and extract into the target's parent.
	let dir = tempdir().unwrap();
	let src = dir.path().join("settings.yml");
	fs::write(&src, b"k: v").unwrap();

	let p = plan_sync_placement(&src, &src, "/app/config.yml");
	assert_eq!(p.entry_name, "config.yml");
	assert_eq!(p.dest_dir, "/app");
}

#[test]
fn placement_single_file_rule_same_basename() {
	// The existing same-basename case still lands the file at the target.
	let dir = tempdir().unwrap();
	let src = dir.path().join("app.txt");
	fs::write(&src, b"x").unwrap();

	let p = plan_sync_placement(&src, &src, "/newdir/app.txt");
	assert_eq!(p.entry_name, "app.txt");
	assert_eq!(p.dest_dir, "/newdir");
}

#[test]
fn placement_single_file_rule_target_at_root() {
	let dir = tempdir().unwrap();
	let src = dir.path().join("app.txt");
	fs::write(&src, b"x").unwrap();

	let p = plan_sync_placement(&src, &src, "/app.txt");
	assert_eq!(p.entry_name, "app.txt");
	assert_eq!(p.dest_dir, "/");
}

#[test]
fn remove_placement_directory_rule_preserves_subpath() {
	// A removal under a directory rule must keep the same subpath the
	// corresponding add/modify produced, so the DELETE inside the container
	// targets exactly what an upload would have written.
	let dir = tempdir().unwrap();
	fs::create_dir(dir.path().join("sub")).unwrap();
	let removed = dir.path().join("sub/b.txt");
	fs::write(&removed, b"b").unwrap();

	let p = plan_remove_placement(RuleShape::Directory, dir.path(), &removed, "/app");
	assert_eq!(p.entry_name, "sub/b.txt");
	assert_eq!(p.dest_dir, "/app");
}

#[test]
fn remove_placement_single_file_rule_honours_renaming_target() {
	// A single-file rule's target renames the file: the deletion must
	// still target the renamed name, not the source basename, so a removal
	// removes the same on-disk artifact the upload created.
	let dir = tempdir().unwrap();
	let src = dir.path().join("settings.yml");
	fs::write(&src, b"k: v").unwrap();

	let p = plan_remove_placement(RuleShape::File, &src, &src, "/app/config.yml");
	assert_eq!(p.entry_name, "config.yml");
	assert_eq!(p.dest_dir, "/app");
}

#[test]
fn rule_shape_reads_the_filesystem() {
	// The shape of a rule is read when the session starts, while the path
	// still exists: a directory rule mirrors a tree, a single-file rule
	// mirrors one file.
	let dir = tempdir().unwrap();
	let file = dir.path().join("f.txt");
	fs::write(&file, b"x").unwrap();
	assert_eq!(rule_shape(dir.path()), RuleShape::Directory);
	assert_eq!(rule_shape(&file), RuleShape::File);
	// A path that is not there yet is not a directory; the watcher warns
	// about it and never watches it.
	assert_eq!(rule_shape(&dir.path().join("missing")), RuleShape::File);
}

#[test]
fn join_container_path_combines_dir_and_entry() {
	// The full container path the DELETE should hit is `dest_dir/entry_name`.
	// The root dir case must not double the separator (`/app`, not `//app`).
	let placement = super::SyncPlacement {
		entry_name: "config.yml".into(),
		dest_dir: "/app".into(),
		shape: super::RuleShape::File,
	};
	assert_eq!(join_container_path(&placement), "/app/config.yml");
	let root = super::SyncPlacement {
		entry_name: "config.yml".into(),
		dest_dir: "/".into(),
		shape: super::RuleShape::File,
	};
	assert_eq!(join_container_path(&root), "/config.yml");
	// An empty entry yields just the directory (the target-dir guard above
	// is what blocks this; the join itself stays well-defined).
	let empty = super::SyncPlacement {
		entry_name: String::new(),
		dest_dir: "/app".into(),
		shape: super::RuleShape::Directory,
	};
	assert_eq!(join_container_path(&empty), "/app");
}

#[test]
fn target_is_on_a_mount_matches_whole_components() {
	// A mount covers its own path and any deeper path component, but not a
	// sibling with a shared string prefix (`/app` does not cover `/application`).
	assert!(target_is_on_a_mount("/app/src", &["/app"]));
	assert!(target_is_on_a_mount("/app", &["/app"]));
	assert!(target_is_on_a_mount("/app/", &["/app"]));
	assert!(target_is_on_a_mount("/app/src", &["/app/"]));
	assert!(!target_is_on_a_mount("/application", &["/app"]));
	assert!(!target_is_on_a_mount("/app", &["/data"]));
	assert!(!target_is_on_a_mount("/app", &[]));
	// A root mount (`/`) covers every absolute path, regardless of depth.
	assert!(target_is_on_a_mount("/anything", &["/"]));
}

#[test]
fn read_only_target_warning_cases() {
	// `read_only: true` with no volumes or tmpfs: the target sits on the
	// read-only root filesystem, so the warning must fire and mention both
	// the target and the literal `read_only: true` so the user can match
	// it against the compose file (#1897).
	let svc: Service = serde_yaml::from_str("read_only: true\nimage: x\n").unwrap();
	let msg = read_only_target_warning("web", &svc, "/app");
	let msg = msg.expect("warning expected for read_only: true with no mount");
	assert!(msg.contains("/app"));
	assert!(msg.contains("read_only: true"));

	// A bind mount that covers the target: the warning must be suppressed,
	// because every sync lands inside the writable mount, not on the root fs.
	let svc: Service =
		serde_yaml::from_str("read_only: true\nimage: x\nvolumes:\n  - ./src:/app\n").unwrap();
	assert_eq!(read_only_target_warning("web", &svc, "/app/src"), None);

	// A tmpfs at the target (with the usual `:size=10m` option, cut at the
	// first `:`) also makes the destination writable: the warning is suppressed.
	let svc: Service =
		serde_yaml::from_str("read_only: true\nimage: x\ntmpfs:\n  - /app:size=10m\n").unwrap();
	assert_eq!(read_only_target_warning("web", &svc, "/app"), None);

	// `read_only: false` (explicit): the container is writable regardless
	// of mount coverage, so there is nothing to warn about.
	let svc: Service = serde_yaml::from_str("read_only: false\nimage: x\n").unwrap();
	assert_eq!(read_only_target_warning("web", &svc, "/app"), None);

	// `read_only` omitted: same as `false`, the default, no warning.
	let svc: Service = serde_yaml::from_str("image: x\n").unwrap();
	assert_eq!(read_only_target_warning("web", &svc, "/app"), None);

	// `volumes_from:` mounts the sibling service's volumes into this
	// container, so the target can be writable even though this function does
	// not resolve the reference. Warn-by-default would be a false positive
	// (#1897).
	let svc: Service =
		serde_yaml::from_str("read_only: true\nimage: x\nvolumes_from:\n  - data\n").unwrap();
	assert_eq!(read_only_target_warning("web", &svc, "/app"), None);
}

// --- container_rel ------------------------------------------------------

/// `Path::join` joins with the platform separator; `container_rel` must
/// always produce POSIX-style `/`. The chain `a/b/c` built from joining on
/// a Linux host is `a/b/c`; the same chain on Windows would otherwise be
/// `a\b\c`. The test pins the joined form.
#[test]
fn container_rel_joins_components_with_posix_separator() {
	let p = Path::new("a").join("b").join("c");
	assert_eq!(container_rel(&p), "a/b/c");
}

/// An empty `Path` produces an empty string: the per-entry upload is the
/// one that has nothing to extract, not a sentinel value.
#[test]
fn container_rel_empty_path_is_empty_string() {
	assert_eq!(container_rel(Path::new("")), "".to_string());
}

/// A single component name is itself, no separators added.
#[test]
fn container_rel_single_component_is_itself() {
	assert_eq!(container_rel(Path::new("hello")), "hello");
}

/// A non-UTF-8 component used to be silently dropped, which collapsed
/// `/p/<0xff>/keep.txt` to `keep.txt` and could overwrite an unrelated
/// container file. The lossy form replaces the non-UTF-8 byte with
/// `U+FFFD` so every component still occupies a slot in the path.
#[cfg(unix)]
#[test]
fn container_rel_keeps_non_utf8_components_as_replacement_chars() {
	use std::ffi::OsStr;
	use std::os::unix::ffi::OsStrExt;
	let p = Path::new(OsStr::from_bytes(b"\xff")).join("keep.txt");
	assert_eq!(container_rel(&p), "\u{FFFD}/keep.txt");
}

// --- normalise_container_path -------------------------------------------

/// `..` removes the previous component, never climbing above the root.
#[test]
fn normalise_container_path_dotdot_drops_the_previous_component() {
	assert_eq!(normalise_container_path("/", "a/../b"), "/b");
}

/// A path that resolves to the root is `/`.
#[test]
fn normalise_container_path_full_climb_returns_root() {
	assert_eq!(normalise_container_path("/", "a/../.."), "/");
}

/// `.` components are dropped, leaving the rest unchanged.
#[test]
fn normalise_container_path_drops_dot_components() {
	assert_eq!(normalise_container_path("/", "a/./b"), "/a/b");
}

/// A file under a plain directory of the rule is reached.
#[cfg(unix)]
#[test]
fn a_path_under_plain_directories_is_reached() {
	let dir = tempdir().unwrap();
	let root = dir.path().canonicalize().unwrap().join("tree");
	fs::create_dir_all(root.join("sub")).unwrap();
	let file = root.join("sub").join("app.conf");
	fs::write(&file, b"CONF").unwrap();
	assert!(reached_without_links(&root, &file));
}

/// A path whose parent directory is a link is not reached, and the link's
/// target is never read through it.
#[cfg(unix)]
#[test]
fn a_path_through_a_linked_directory_is_not_reached() {
	let dir = tempdir().unwrap();
	let base = dir.path().canonicalize().unwrap();
	let root = base.join("tree");
	let outside = base.join("outside");
	fs::create_dir(&root).unwrap();
	fs::create_dir(&outside).unwrap();
	fs::write(outside.join("secret"), b"SECRET").unwrap();
	std::os::unix::fs::symlink(&outside, root.join("link")).unwrap();
	assert!(!reached_without_links(
		&root,
		&root.join("link").join("secret")
	));
}

/// A link that is the path itself is reached: it is copied as a link.
#[cfg(unix)]
#[test]
fn a_link_that_is_the_path_itself_is_reached() {
	let dir = tempdir().unwrap();
	let root = dir.path().canonicalize().unwrap().join("tree");
	fs::create_dir(&root).unwrap();
	std::os::unix::fs::symlink("elsewhere", root.join("app.conf")).unwrap();
	assert!(reached_without_links(&root, &root.join("app.conf")));
}

/// A path that is not under the rule's root is not reached.
#[test]
fn a_path_outside_the_root_is_not_reached() {
	assert!(!reached_without_links(
		Path::new("/p/tree"),
		Path::new("/p/other/file")
	));
}

/// An event reached through a link inside a rule's root uploads nothing, and the
/// skip is recorded once for the rule.
#[cfg(unix)]
#[tokio::test]
async fn an_event_reached_through_a_link_in_the_rule_dispatches_nothing() {
	use super::super::filtering::uploads::Uploads;
	use super::super::{Engine, RuleEntry, WatchState};
	use crate::engine::fake_podman;
	use std::sync::Arc;

	let dir = tempdir().unwrap();
	let base = dir.path().canonicalize().unwrap();
	let src = base.join("src");
	let outside = base.join("outside");
	fs::create_dir(&src).unwrap();
	fs::create_dir(&outside).unwrap();
	fs::write(outside.join("secret.txt"), b"secret").unwrap();
	std::os::unix::fs::symlink(&outside, src.join("link")).unwrap();
	let fake = fake_podman::start(|_, _| (200, String::new()));
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), base.clone());
	let file = crate::parse_str("services:\n  web:\n    image: alpine:latest\n").unwrap();
	let rules = vec![RuleEntry {
		running: true,
		service_name: "web".into(),
		container_name: "proj-web-1".into(),
		rule: WatchRule {
			path: "./src".into(),
			action: WatchAction::Sync,
			target: Some("/app".into()),
			initial_sync: true,
			..Default::default()
		},
		abs_path: src.clone(),
		build_context_abs: None,
		build_context_patterns: Vec::new(),
		mounts: Arc::new(Vec::new()),
		shape: RuleShape::Directory,
		uploads: Arc::new(std::sync::Mutex::new(Uploads::default())),
		refused_removals: Default::default(),
	}];
	let mut state = WatchState {
		ensured: HashSet::new(),
		legacy_ignored_warned: HashSet::new(),
		legacy_included_warned: HashSet::new(),
		link_skip_warned: HashSet::new(),
		lock_per_action: false,
	};
	let mut done = HashSet::new();
	let through_link = src.join("link").join("secret.txt");
	engine
		.dispatch_batch(
			&file,
			std::slice::from_ref(&through_link),
			&rules,
			&mut state,
			&mut done,
		)
		.await;
	let uploads = fake
		.requests
		.lock()
		.unwrap()
		.iter()
		.filter(|request| request.starts_with("PUT "))
		.count();
	assert_eq!(uploads, 0, "a file reached through a link was uploaded");
	assert_eq!(state.link_skip_warned.len(), 1);
}
