//! Shared `.dockerignore` / `.containerignore` matcher.
//!
//! The build-context tar loop and the watch engine share the rule parsing and
//! the glob matcher here. They differ on one point: a build anchors a pattern
//! without a slash at the root of the context ([`is_ignored_anchored`]), as
//! Docker does, while watch matches its file name at any depth ([`evaluate`]).
//! Both read the ignore file the same way: a link is followed when it resolves
//! to a file inside the context ([`read_linked_within`]). The build reports a
//! link it cannot follow; watch passes over that name and reads the next one
//! ([`read_patterns`]).
//!
//! The matcher follows `.dockerignore` semantics:
//!
//! - patterns are evaluated in order, **last match wins** (a leading `!`
//!   re-includes a path that an earlier pattern excluded)
//! - patterns use `/` as a separator regardless of the host's path separator
//! - `*` and `?` match a single path segment; `**` matches any number of
//!   segments, including `/`
//!
//! [`evaluate`] also returns the "did any pattern match" signal the watch engine
//! needs to keep a negation authoritative when the legacy project-relative
//! fallback runs alongside.

use std::path::Path;

mod glob;

/// Read the patterns from `context`'s active ignore file.
///
/// Returns the `(name, patterns)` pair of the watch engine: `name` is
/// `.containerignore` or `.dockerignore`, `patterns` is the trimmed,
/// comment-stripped, non-empty line list. Exactly one file applies, never the
/// union, matching podman-build(1). The build reads its ignore file in
/// `build/context/ignore_file.rs`, which also considers the Dockerfile's own
/// names.
///
/// A link is followed only when it resolves to a file inside the context, as
/// the build follows it. A link that leaves the context, cannot be resolved or
/// names something that is not a readable file is passed over, and the next
/// name is read. A file that is missing, or that is not a regular file, is
/// skipped the same way. Any other failure, such as a file that is unreadable,
/// too large or not text, is an error: carrying on without the rules would ship
/// the files the operator meant to keep out.
pub(in crate::backends::engine) fn try_read_patterns(
	context: &Path,
) -> std::io::Result<(&'static str, Vec<String>)> {
	for name in [".containerignore", ".dockerignore"] {
		let path = context.join(name);
		let content = match std::fs::symlink_metadata(&path) {
			Ok(meta) if meta.file_type().is_symlink() => match read_linked_within(context, &path) {
				Ok(content) => content,
				Err(e)
					if matches!(
						e.kind(),
						std::io::ErrorKind::NotFound | std::io::ErrorKind::InvalidInput
					) || is_link_loop(&e) =>
				{
					continue;
				}
				Err(e) => return Err(e),
			},
			Ok(_) => match crate::filesystem::read_to_string_capped(&path) {
				Ok(content) => content,
				Err(e)
					if matches!(
						e.kind(),
						std::io::ErrorKind::NotFound | std::io::ErrorKind::InvalidInput
					) =>
				{
					continue;
				}
				Err(e) => return Err(e),
			},
			Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
			Err(e) => return Err(e),
		};
		return Ok((name, parse_patterns(&content)));
	}
	Ok((".containerignore", Vec::new()))
}

/// Whether `error` says a link could not be resolved because it goes in a
/// circle. The stable `ErrorKind` values have none for it, so it is read from
/// the code of the platform.
fn is_link_loop(error: &std::io::Error) -> bool {
	#[cfg(unix)]
	{
		error.raw_os_error() == Some(libc::ELOOP)
	}
	#[cfg(windows)]
	{
		use windows_sys::Win32::Foundation::ERROR_CANT_RESOLVE_FILENAME;
		error.raw_os_error() == i32::try_from(ERROR_CANT_RESOLVE_FILENAME).ok()
	}
	#[cfg(not(any(unix, windows)))]
	{
		let _ = error;
		false
	}
}

/// The text of an ignore file that is a link, read from the file it resolves
/// to, which must lie inside `context`. A link that leaves the context is an
/// `InvalidInput` error, as a link to something that is not a file is.
pub(in crate::backends::engine) fn read_linked_within(
	context: &Path,
	link: &Path,
) -> std::io::Result<String> {
	let root = std::fs::canonicalize(context)?;
	let target = std::fs::canonicalize(link)?;
	if !target.starts_with(&root) {
		return Err(std::io::Error::new(
			std::io::ErrorKind::InvalidInput,
			"the ignore file is a link out of the build context",
		));
	}
	crate::filesystem::read_to_string_capped(target)
}

/// [`try_read_patterns`] for callers that can only act on a list: a failure
/// reads as no patterns. The watch engine calls it; the build does not.
pub(in crate::backends::engine) fn read_patterns(context: &Path) -> (&'static str, Vec<String>) {
	try_read_patterns(context).unwrap_or((".containerignore", Vec::new()))
}

/// The rules an ignore file holds: its lines without the byte order mark, the
/// `#` lines that start in column one dropped, the blank lines dropped, and
/// each rule trimmed.
pub(in crate::backends::engine) fn parse_patterns(content: &str) -> Vec<String> {
	content
		.trim_start_matches('\u{feff}')
		.lines()
		.filter(|l| !l.starts_with('#'))
		.map(|l| l.trim().to_string())
		.filter(|l| !l.is_empty())
		.collect()
}

/// Decide whether `path` is excluded from the build context.
///
/// Patterns are evaluated in order and the **last** match wins, matching Docker
/// `.dockerignore` semantics: a leading `!` re-includes a path that an earlier
/// pattern excluded. So `*.log` then `!keep.log` ignores every log except
/// `keep.log`.
/// A relative path in the form `.dockerignore` patterns are written in.
///
/// Patterns always use `/`, and `Path` on Windows yields `\`, so matching the
/// raw string meant no pattern below the top level ever matched there:
/// `vendor/` silently ignored nothing. The tar writer already normalises, so
/// the entry names and the ignore check disagreed about the same file. Found
/// by a negation test failing on the Windows runner only.
pub(in crate::backends::engine) fn to_ignore_path(rel: &std::path::Path) -> String {
	let s = rel.to_string_lossy();
	if std::path::MAIN_SEPARATOR == '/' {
		s.into_owned()
	} else {
		s.replace(std::path::MAIN_SEPARATOR, "/")
	}
}

/// Could any negation pattern re-include something under `dir`?
///
/// Conservative on purpose: a `true` costs a descent that the leaf filter
/// then throws away, while a wrong `false` silently drops a file the user
/// asked to keep. Normalize literal exceptions before comparing their paths;
/// wildcard or escaped exceptions conservatively keep descent enabled.
pub(in crate::backends::engine) fn negation_could_reach(dir: &str, patterns: &[String]) -> bool {
	patterns
		.iter()
		.filter_map(|p| p.trim().strip_prefix('!'))
		.any(|p| {
			let p = normalize(p);
			!p.is_empty()
				&& (dir.is_empty()
					|| p.contains(['*', '?', '[', '\\'])
					|| p == dir
					|| p.strip_prefix(dir).is_some_and(|s| s.starts_with('/'))
					|| dir
						.strip_prefix(p.as_str())
						.is_some_and(|s| s.starts_with('/')))
		})
}

/// `Some(true)` if `path` is excluded by `patterns` (a positive pattern
/// matched last), `Some(false)` if `path` is re-included (a leading `!`
/// pattern matched last), `None` if no pattern matched at all.
///
/// `None` is the signal a caller needs to keep a `!` negation authoritative
/// when running an older project-relative matcher as a fallback: a `!`
/// pattern that matched must not be silently overridden by the older rule
/// deciding the path should be ignored.
pub(in crate::backends::engine) fn evaluate(path: &str, patterns: &[String]) -> Option<bool> {
	evaluate_with(path, patterns, false)
}

/// [`evaluate`] with the anchoring chosen by the caller: when `anchored`, a
/// pattern without a slash is matched against the whole path, not its file name.
fn evaluate_with(path: &str, patterns: &[String], anchored: bool) -> Option<bool> {
	let mut last: Option<bool> = None;
	for pattern in patterns {
		let pattern = pattern.trim();
		let (negated, pat) = match pattern.strip_prefix('!') {
			Some(rest) => (true, rest.trim()),
			None => (false, pattern),
		};
		if pattern_matches_with(pat, path, anchored) {
			last = Some(!negated);
		}
	}
	last
}

/// Decide whether `path` is excluded from a build context, with the rules
/// anchored at the root of the context: a pattern without a slash names an
/// entry at the root only, as Docker reads it. `**/` reaches any depth.
pub(in crate::backends::engine) fn is_ignored_anchored(path: &str, patterns: &[String]) -> bool {
	evaluate_with(path, patterns, true).unwrap_or(false)
}

/// Decide whether `path` is excluded under the file-name rule of the watch
/// engine: a pattern without a slash matches the file name at any depth.
#[cfg(any(test, feature = "test-helpers"))]
pub(in crate::backends::engine) fn is_ignored(path: &str, patterns: &[String]) -> bool {
	evaluate(path, patterns).unwrap_or(false)
}

/// Match a single (already de-negated) `.dockerignore` pattern against `path`,
/// under the file-name rule.
#[cfg(feature = "test-helpers")]
pub(in crate::backends::engine) fn pattern_matches(pattern: &str, path: &str) -> bool {
	pattern_matches_with(pattern, path, false)
}

/// The single-pattern match of [`evaluate_with`], with the anchoring chosen by
/// the caller.
fn pattern_matches_with(pattern: &str, path: &str, anchored: bool) -> bool {
	let pattern = normalize(pattern);
	if pattern.is_empty() {
		return false;
	}
	let wildcard = pattern.contains(['*', '?', '[', '\\']);
	let matches = |candidate: &str| {
		if wildcard {
			glob_match_with(&pattern, candidate, anchored)
		} else {
			candidate == pattern
		}
	};
	if matches(path) {
		return true;
	}
	// A matched directory excludes its descendants, including when its name
	// was matched by a glob. Each later negation gets the same parent checks.
	path.match_indices('/')
		.any(|(end, _)| matches(&path[..end]))
}

fn normalize(pattern: &str) -> String {
	let pattern = pattern.trim();
	let absolute = pattern.starts_with('/');
	let mut parts = Vec::new();
	for part in pattern.split('/') {
		match part {
			"" | "." => {}
			".." if parts.last().is_some_and(|p| *p != "..") => {
				parts.pop();
			}
			".." if absolute => {}
			_ => parts.push(part),
		}
	}
	parts.join("/")
}

/// Match path against a glob pattern.
///
/// Patterns without `/` are matched against the filename only, so `*.log`
/// excludes both `error.log` and `logs/error.log`. A single `*` never crosses a
/// `/` boundary; `**` matches any number of path segments (including `/`), so
/// `**/*.key` and `a/**/b` work like Docker.
#[cfg(any(test, feature = "test-helpers"))]
pub(in crate::backends::engine) fn glob_match(pattern: &str, path: &str) -> bool {
	glob_match_with(pattern, path, false)
}

/// The glob match behind `pattern_matches`, with the anchoring chosen by the
/// caller.
fn glob_match_with(pattern: &str, path: &str, anchored: bool) -> bool {
	if !anchored && !pattern.contains('/') && !pattern.contains("**") {
		let filename = path.rsplit('/').next().unwrap_or(path);
		return glob_rec(pattern.as_bytes(), filename.as_bytes());
	}
	glob_rec(pattern.as_bytes(), path.as_bytes())
}

/// Glob matcher: `?` matches one non-`/` char, `*` matches any run of non-`/`
/// chars, `**` matches any run including `/`, and `**/` may also match zero
/// directories.
///
/// The pattern is run as a set of positions advanced one byte of `s` at a time,
/// so the cost is `pat.len() * s.len()` however many wildcards are stacked. The
/// earlier recursive matcher retried every split of every wildcard and took
/// exponential time on inputs such as `*a*a*a*a*a*a*b` against a run of `a`.
pub(in crate::backends::engine) fn glob_rec(pat: &[u8], s: &[u8]) -> bool {
	if !pat.is_ascii() || !s.is_ascii() || pat.contains(&b'[') || pat.contains(&b'\\') {
		return glob::matches(pat, s);
	}
	let n = pat.len();
	let mut cur = vec![false; n + 1];
	let mut stay = vec![false; n + 1];
	cur[0] = true;
	close(pat, &mut cur, &stay);
	for &c in s {
		let mut next = vec![false; n + 1];
		stay.iter_mut().for_each(|b| *b = false);
		for i in 0..n {
			if !cur[i] {
				continue;
			}
			if pat[i..].starts_with(b"**") {
				stay[i] = true;
			} else {
				match pat[i] {
					b'*' => stay[i] = c != b'/',
					b'?' => next[i + 1] |= c != b'/',
					lit => next[i + 1] |= lit == c,
				}
			}
		}
		close(pat, &mut next, &stay);
		cur = next;
	}
	cur[n]
}

/// Add the positions reachable without consuming input. `set` holds the
/// positions just entered and `stay` the wildcards that consumed this byte and
/// remain active. A `*` or `**` may match nothing; `**/` may match zero
/// directories, but only when entered, not on every byte it goes on to consume.
/// Every such move goes forward, so one pass in index order is enough.
fn close(pat: &[u8], set: &mut [bool], stay: &[bool]) {
	for i in 0..pat.len() {
		let entered = set[i];
		if !entered && !stay[i] {
			continue;
		}
		set[i] = true;
		if pat[i..].starts_with(b"**") {
			set[i + 2] = true;
			if entered && pat.get(i + 2) == Some(&b'/') {
				set[i + 3] = true;
			}
		} else if pat[i] == b'*' {
			set[i + 1] = true;
		}
	}
}
