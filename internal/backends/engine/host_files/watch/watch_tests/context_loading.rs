// --- build-context ignore loading -------------------------------------------

#[test]
fn local_build_context_patterns_loads_dockerignore() {
	// End-to-end: the build context's `.dockerignore` must be loaded by
	// `local_build_context_patterns` and made available to the
	// per-event pipeline. A `.log` file under the rule's path is then
	// ignored by the build-context pattern.
	let tmp = tempfile::tempdir().unwrap();
	let build_dir = tmp.path();
	std::fs::write(build_dir.join(".dockerignore"), b"*.log\n").unwrap();
	let service_yaml = format!("services:\n  web:\n    build: {}\n", build_dir.display());
	let file = crate::compose::parse_str(&service_yaml).unwrap();
	let service = file.services.get("web").unwrap();
	let (ctx_abs, ctx_patterns) =
		crate::engine::watch::ignore_filter::local_build_context_patterns(tmp.path(), service);
	assert!(
		ctx_abs.is_some(),
		"local build context must be resolved for a service with build: <local path>"
	);
	assert_eq!(
		ctx_patterns,
		vec!["*.log".to_string()],
		"patterns loaded from the build context's `.dockerignore`"
	);
}

#[test]
fn local_build_context_patterns_omits_for_image_only_service() {
	// A service with no `build:` block (image-based) must not pretend
	// to have a build context or load any `.dockerignore`.
	let yaml = "services:\n  web:\n    image: alpine:latest\n";
	let file = crate::compose::parse_str(yaml).unwrap();
	let service = file.services.get("web").unwrap();
	let (ctx_abs, ctx_patterns) = crate::engine::watch::ignore_filter::local_build_context_patterns(
		std::path::Path::new("/tmp"),
		service,
	);
	assert!(ctx_abs.is_none(), "image-only service has no build context");
	assert!(ctx_patterns.is_empty());
}

// A link that cannot be followed is passed over, and the next name is read; the
// build reports the same link as an error.

#[cfg(unix)]
#[test]
fn a_dockerignore_link_inside_the_context_is_read_by_watch() {
	let tmp = tempfile::tempdir().unwrap();
	std::fs::write(tmp.path().join("rules.ignore"), b"*.log\n").unwrap();
	std::os::unix::fs::symlink("rules.ignore", tmp.path().join(".dockerignore")).unwrap();
	let (name, patterns) =
		crate::engine::context::ignore_patterns::try_read_patterns(tmp.path()).unwrap();
	assert_eq!(name, ".dockerignore");
	assert_eq!(patterns, vec!["*.log".to_string()]);
}

#[cfg(unix)]
#[test]
fn a_dockerignore_link_that_is_broken_reads_as_no_patterns() {
	let tmp = tempfile::tempdir().unwrap();
	std::os::unix::fs::symlink("missing.ignore", tmp.path().join(".dockerignore")).unwrap();
	let (name, patterns) =
		crate::engine::context::ignore_patterns::try_read_patterns(tmp.path()).unwrap();
	assert_eq!(name, ".containerignore");
	assert!(patterns.is_empty());
	let (_, patterns) = crate::engine::context::ignore_patterns::read_patterns(tmp.path());
	assert!(patterns.is_empty());
}

#[cfg(unix)]
#[test]
fn a_dockerignore_link_to_a_directory_reads_as_no_patterns() {
	let tmp = tempfile::tempdir().unwrap();
	std::fs::create_dir(tmp.path().join("rules.d")).unwrap();
	std::os::unix::fs::symlink("rules.d", tmp.path().join(".dockerignore")).unwrap();
	let (name, patterns) =
		crate::engine::context::ignore_patterns::try_read_patterns(tmp.path()).unwrap();
	assert_eq!(name, ".containerignore");
	assert!(patterns.is_empty());
}

#[cfg(unix)]
#[test]
fn a_dockerignore_link_out_of_the_context_reads_as_no_patterns() {
	let outside = tempfile::tempdir().unwrap();
	std::fs::write(outside.path().join("rules.ignore"), b"*.log\n").unwrap();
	let tmp = tempfile::tempdir().unwrap();
	std::os::unix::fs::symlink(
		outside.path().join("rules.ignore"),
		tmp.path().join(".dockerignore"),
	)
	.unwrap();
	let (name, patterns) =
		crate::engine::context::ignore_patterns::try_read_patterns(tmp.path()).unwrap();
	assert_eq!(name, ".containerignore");
	assert!(patterns.is_empty());
}

/// A `.containerignore` that is a broken link does not hide the `.dockerignore`
/// beside it: watch reads the rules that name still gives, so `.env` stays out.
#[cfg(unix)]
#[test]
fn a_containerignore_link_that_is_broken_is_passed_over_for_dockerignore() {
	let tmp = tempfile::tempdir().unwrap();
	std::fs::write(tmp.path().join(".dockerignore"), b".env\nnode_modules\n").unwrap();
	std::os::unix::fs::symlink("missing.ignore", tmp.path().join(".containerignore")).unwrap();
	let (name, patterns) =
		crate::engine::context::ignore_patterns::try_read_patterns(tmp.path()).unwrap();
	assert_eq!(name, ".dockerignore");
	assert_eq!(
		patterns,
		vec![".env".to_string(), "node_modules".to_string()]
	);
	let (name, patterns) = crate::engine::context::ignore_patterns::read_patterns(tmp.path());
	assert_eq!(name, ".dockerignore");
	assert_eq!(
		patterns,
		vec![".env".to_string(), "node_modules".to_string()]
	);
}

/// The same holds for a `.containerignore` link that leaves the context.
#[cfg(unix)]
#[test]
fn a_containerignore_link_out_of_the_context_is_passed_over_for_dockerignore() {
	let outside = tempfile::tempdir().unwrap();
	std::fs::write(outside.path().join("rules.ignore"), b"*\n").unwrap();
	let tmp = tempfile::tempdir().unwrap();
	std::fs::write(tmp.path().join(".dockerignore"), b".env\n").unwrap();
	std::os::unix::fs::symlink(
		outside.path().join("rules.ignore"),
		tmp.path().join(".containerignore"),
	)
	.unwrap();
	let (name, patterns) = crate::engine::context::ignore_patterns::read_patterns(tmp.path());
	assert_eq!(name, ".dockerignore");
	assert_eq!(patterns, vec![".env".to_string()]);
}

/// A `.dockerignore` that is a directory is not an ignore file, so the watch
/// engine reads no rules and does not fail.
#[cfg(unix)]
#[test]
fn a_dockerignore_that_is_a_directory_reads_as_no_patterns() {
	let tmp = tempfile::tempdir().unwrap();
	std::fs::create_dir(tmp.path().join(".dockerignore")).unwrap();
	let (name, patterns) =
		crate::engine::context::ignore_patterns::try_read_patterns(tmp.path()).unwrap();
	assert_eq!(name, ".containerignore");
	assert!(patterns.is_empty());
}

/// A `.dockerignore` that is a named pipe is skipped at once: the read does not
/// wait for a writer that never comes.
#[cfg(unix)]
#[test]
fn a_dockerignore_that_is_a_fifo_is_skipped_without_waiting_for_a_writer() {
	let tmp = tempfile::tempdir().unwrap();
	let status = std::process::Command::new("mkfifo")
		.arg(tmp.path().join(".dockerignore"))
		.status()
		.expect("mkfifo");
	assert!(status.success());
	let (tx, rx) = std::sync::mpsc::channel();
	let dir = tmp.path().to_path_buf();
	std::thread::spawn(move || {
		let _ = tx.send(crate::engine::context::ignore_patterns::try_read_patterns(
			&dir,
		));
	});
	let (name, patterns) = rx
		.recv_timeout(std::time::Duration::from_secs(10))
		.expect("the read of a named pipe did not return within 10 seconds")
		.unwrap();
	assert_eq!(name, ".containerignore");
	assert!(patterns.is_empty());
}

/// An ignore file that is too large, or that is not text, is an error, so the
/// rules it holds are never silently replaced by none.
#[test]
fn an_ignore_file_too_large_or_not_text_is_an_error() {
	let big = tempfile::tempdir().unwrap();
	let file = std::fs::File::create(big.path().join(".dockerignore")).unwrap();
	file.set_len(crate::filesystem::MAX_FILE_BYTES + 1).unwrap();
	let err = crate::engine::context::ignore_patterns::try_read_patterns(big.path())
		.expect_err("an ignore file over the cap must fail the read");
	assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);

	let text = tempfile::tempdir().unwrap();
	std::fs::write(text.path().join(".dockerignore"), b"\xff\xfe\n").unwrap();
	let err = crate::engine::context::ignore_patterns::try_read_patterns(text.path())
		.expect_err("an ignore file that is not UTF-8 must fail the read");
	assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
}

/// A `.containerignore` link that resolves inside the context is the file read,
/// and the `.dockerignore` beside it is not merged in.
#[cfg(unix)]
#[test]
fn a_containerignore_link_inside_the_context_is_read_before_dockerignore() {
	let tmp = tempfile::tempdir().unwrap();
	std::fs::write(tmp.path().join("rules.ignore"), b"*.log\n").unwrap();
	std::os::unix::fs::symlink("rules.ignore", tmp.path().join(".containerignore")).unwrap();
	std::fs::write(tmp.path().join(".dockerignore"), b"*.tmp\n").unwrap();
	let (name, patterns) =
		crate::engine::context::ignore_patterns::try_read_patterns(tmp.path()).unwrap();
	assert_eq!(name, ".containerignore");
	assert_eq!(patterns, vec!["*.log".to_string()]);
}

/// A `.dockerignore` that is a chain of links ending in a cycle, or a link to
/// itself, gives the watch no rules, as a broken link does, and the read
/// returns.
#[cfg(unix)]
#[test]
fn a_dockerignore_that_links_in_a_circle_reads_like_a_broken_one() {
	let cases: [&[(&str, &str)]; 3] = [
		&[(".dockerignore", "nowhere")],
		&[(".dockerignore", "one"), ("one", "two"), ("two", "one")],
		&[(".dockerignore", ".dockerignore")],
	];
	for links in cases {
		let tmp = tempfile::tempdir().unwrap();
		for (link, target) in links {
			std::os::unix::fs::symlink(target, tmp.path().join(link)).unwrap();
		}
		let (tx, rx) = std::sync::mpsc::channel();
		let dir = tmp.path().to_path_buf();
		std::thread::spawn(move || {
			let _ = tx.send(crate::engine::context::ignore_patterns::read_patterns(&dir));
		});
		let (name, patterns) = rx
			.recv_timeout(std::time::Duration::from_secs(10))
			.expect("the read of a circular link did not return within 10 seconds");
		assert_eq!(name, ".containerignore", "{links:?}");
		assert!(patterns.is_empty(), "{links:?}: {patterns:?}");
	}
}

/// A `.containerignore` that links in a circle is passed over like a broken
/// one, so the rules of the `.dockerignore` beside it apply.
#[cfg(unix)]
#[test]
fn a_containerignore_that_links_in_a_circle_gives_way_to_dockerignore() {
	let cases: [&[(&str, &str)]; 2] = [
		&[(".containerignore", "one"), ("one", "two"), ("two", "one")],
		&[(".containerignore", ".containerignore")],
	];
	for links in cases {
		let tmp = tempfile::tempdir().unwrap();
		std::fs::write(tmp.path().join(".dockerignore"), b"*.tmp\n").unwrap();
		for (link, target) in links {
			std::os::unix::fs::symlink(target, tmp.path().join(link)).unwrap();
		}
		let (name, patterns) =
			crate::engine::context::ignore_patterns::try_read_patterns(tmp.path()).unwrap();
		assert_eq!(name, ".dockerignore", "{links:?}");
		assert_eq!(patterns, vec!["*.tmp".to_string()], "{links:?}");
	}
}

/// A link to a sibling directory whose name starts with the context's name is
/// out of the context: a shared prefix of the path is not being inside it.
#[cfg(unix)]
#[test]
fn a_link_into_a_sibling_named_like_the_context_is_passed_over() {
	let base = tempfile::tempdir().unwrap();
	let ctx = base.path().join("ctx");
	let evil = base.path().join("ctx-evil");
	std::fs::create_dir(&ctx).unwrap();
	std::fs::create_dir(&evil).unwrap();
	std::fs::write(evil.join("rules.ignore"), b"*.log\n").unwrap();
	std::os::unix::fs::symlink(evil.join("rules.ignore"), ctx.join(".containerignore")).unwrap();
	std::fs::write(ctx.join(".dockerignore"), b".env\n").unwrap();
	let err = crate::engine::context::ignore_patterns::read_linked_within(
		&ctx,
		&ctx.join(".containerignore"),
	)
	.expect_err("a link into ctx-evil is not inside the context");
	assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
	let (name, patterns) =
		crate::engine::context::ignore_patterns::try_read_patterns(&ctx).unwrap();
	assert_eq!(name, ".dockerignore");
	assert_eq!(patterns, vec![".env".to_string()]);
}

/// A link that leaves the context through another link is passed over too: no
/// file outside the context is read, and no rules come from it.
#[cfg(unix)]
#[test]
fn a_link_chain_that_leaves_the_context_is_passed_over() {
	let base = tempfile::tempdir().unwrap();
	let ctx = base.path().join("ctx");
	let outside = base.path().join("outside");
	std::fs::create_dir(&ctx).unwrap();
	std::fs::create_dir(&outside).unwrap();
	std::fs::write(outside.join("rules.ignore"), b"*.log\n").unwrap();
	std::os::unix::fs::symlink(outside.join("rules.ignore"), ctx.join("inner.ignore")).unwrap();
	std::os::unix::fs::symlink("inner.ignore", ctx.join(".dockerignore")).unwrap();
	let (name, patterns) =
		crate::engine::context::ignore_patterns::try_read_patterns(&ctx).unwrap();
	assert_eq!(name, ".containerignore");
	assert!(patterns.is_empty(), "{patterns:?}");
}

/// A linked ignore file over the size cap is an error, as the regular file is,
/// and is not swallowed as no rules at all.
#[cfg(unix)]
#[test]
fn a_linked_ignore_file_over_the_cap_is_an_error() {
	let tmp = tempfile::tempdir().unwrap();
	let file = std::fs::File::create(tmp.path().join("rules.ignore")).unwrap();
	file.set_len(crate::filesystem::MAX_FILE_BYTES + 1).unwrap();
	std::os::unix::fs::symlink("rules.ignore", tmp.path().join(".dockerignore")).unwrap();
	let err = crate::engine::context::ignore_patterns::try_read_patterns(tmp.path())
		.expect_err("a linked ignore file over the cap must fail the read");
	assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
}
