//! Anchor relative paths of externally-imported content to their source dir.
//!
//! A service pulled in via `include:` or an external `extends: { file: ... }`
//! carries paths (build context, env_file, bind-mount sources, secret/config
//! files, the policy of an `x-podup-ingress` declaration) that the compose spec
//! resolves relative to the directory of the file that defined them, not the
//! top-level project directory. The engine resolves
//! every relative path against a single project base directory, so before such
//! content is merged we rewrite its relative paths to absolute paths anchored at
//! the imported file's directory. Absolute paths then pass through the engine's
//! base-directory resolution unchanged.

use std::path::Path;

use crate::host_path::{self, PathStyle};

use super::super::types::{
	BuildConfig, ComposeFile, EnvFile, EnvFileEntry, ExtendsConfig, Service, VolumeMount,
	VolumeType,
};

/// Anchor every path-bearing field of an imported compose file to `dir`.
pub(in super::super) fn anchor_compose_file(file: &mut ComposeFile, dir: &Path) {
	for svc in file.services_and_jobs_mut() {
		anchor_service(svc, dir);
	}
	for secret in file.secrets.values_mut() {
		if let Some(f) = secret.file.as_deref().and_then(|f| anchor_fs(f, dir)) {
			secret.file = Some(f);
		}
	}
	for config in file.configs.values_mut() {
		if let Some(f) = config.file.as_deref().and_then(|f| anchor_fs(f, dir)) {
			config.file = Some(f);
		}
	}
}

/// Anchor the path-bearing fields of a single service to `dir`.
pub(in super::super) fn anchor_service(svc: &mut Service, dir: &Path) {
	anchor_extends(svc, dir);
	for step in &mut svc.pre_start {
		anchor_service(step, dir);
	}
	if let Some(build) = svc.build.as_mut() {
		match build {
			BuildConfig::Context(c) => {
				if let Some(a) = anchor_context(c, dir) {
					*c = a;
				}
			}
			BuildConfig::Config { context, .. } => {
				// An absent `context` defaults to the project directory `.`;
				// anchor that default to the included file's directory so a
				// `dockerfile_inline`-only build resolves against the right dir.
				let effective = context.as_deref().unwrap_or(".");
				if let Some(a) = anchor_context(effective, dir) {
					*context = Some(a);
				}
			}
		}
	}
	// The policy of the filter is a file the declaration names, anchored like the
	// build context and the env files above.
	if let Some(spec) = svc.ingress.as_mut() {
		if let Some(anchored) = anchor_fs(&spec.policy, dir) {
			spec.policy = anchored;
		}
	}

	match &mut svc.env_file {
		EnvFile::Empty => {}
		EnvFile::Single(e) => anchor_env_entry(e, dir),
		EnvFile::List(list) => {
			for e in list.iter_mut() {
				anchor_env_entry(e, dir);
			}
		}
	}

	for v in svc.volumes.iter_mut() {
		match v {
			VolumeMount::Short(s) => {
				if let Some(a) = anchor_short_volume(s, dir) {
					*s = a;
				}
			}
			VolumeMount::Long {
				volume_type: VolumeType::Bind,
				source: Some(src),
				..
			} => {
				if let Some(a) = anchor_bind(src, dir) {
					*src = a;
				}
			}
			VolumeMount::Long { .. } => {}
		}
	}
}

/// Anchor the file an `extends:` names to `dir`.
///
/// The path is relative to the file that declares the service, so a service
/// that arrived through an `include:` has to keep pointing at the base file
/// next to that include and not at the top-level project's directory.
fn anchor_extends(svc: &mut Service, dir: &Path) {
	let Some(extends) = svc.extends.as_mut() else {
		return;
	};
	if let ExtendsConfig::Long {
		file: Some(file), ..
	} = extends
	{
		if let Some(anchored) = anchor_fs(file, dir) {
			*file = anchored;
		}
	}
}

/// A path is anchorable when it is relative and not a `~` home reference
/// (home expansion happens later, against the user's home, not the file dir).
fn anchor_fs(path: &str, dir: &Path) -> Option<String> {
	if path.is_empty() || path.starts_with('~') || Path::new(path).is_absolute() {
		return None;
	}
	Some(join_anchor(dir, path))
}

/// Build contexts may be Git/URL references, which must not be anchored.
fn anchor_context(context: &str, dir: &Path) -> Option<String> {
	if context.contains("://") || context.starts_with("git@") {
		return None;
	}
	anchor_fs(context, dir)
}

/// Only explicit relative bind sources (`./x`, `../x`) are anchored; named
/// volumes, absolute paths, and `~` references are left untouched.
fn anchor_bind(src: &str, dir: &Path) -> Option<String> {
	src.starts_with('.').then(|| join_anchor(dir, src))
}

/// `src` anchored to `dir`, see [`join_anchor`].
fn join_anchor(dir: &Path, src: &str) -> String {
	host_path::join_anchor(&dir.to_string_lossy(), src, PathStyle::host())
}

/// Anchor the source of a short-form entry, `./data:/data:ro`, and keep the rest
/// of the text as it was. Only a source that starts with `.` is anchored; a
/// drive, a named volume or an absolute path is left as it is.
fn anchor_short_volume(s: &str, dir: &Path) -> Option<String> {
	anchor_short_volume_in(s, &dir.to_string_lossy(), PathStyle::host())
}

/// [`anchor_short_volume`] with the folder text and the path rules as arguments.
pub(super) fn anchor_short_volume_in(s: &str, dir: &str, style: PathStyle) -> Option<String> {
	// The source ends at the first colon after a leading drive prefix, the same
	// rule the short-form parser uses, so `\\?\C:` is never taken as the source.
	let scan_from = host_path::volume_drive_len(s);
	let src_end = s[scan_from..].find(':').map_or(s.len(), |i| scan_from + i);
	let src = &s[..src_end];
	src.starts_with('.').then(|| {
		let mut out = host_path::join_anchor(dir, src, style);
		out.push_str(&s[src_end..]);
		out
	})
}

fn anchor_env_entry(entry: &mut EnvFileEntry, dir: &Path) {
	match entry {
		EnvFileEntry::Path(p) => {
			if let Some(a) = anchor_fs(p, dir) {
				*p = a;
			}
		}
		EnvFileEntry::Config { path, .. } => {
			if let Some(a) = anchor_fs(path, dir) {
				*path = a;
			}
		}
	}
}

#[cfg(test)]
#[path = "anchor_tests.rs"]
mod tests;
