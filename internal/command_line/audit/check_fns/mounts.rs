//! Podman 6.2.1 adds `nosuid` and `nodev` to every tmpfs, bind, and named
//! volume unless the options say `suid` or `dev`. It never adds `noexec`, and
//! refuses a mount that gives both `noexec` and `exec`.

use podup::compose::types::{ComposeFile, Service, VolumeMount, VolumeType};

use super::{finding, Finding};

/// Finds declared tmpfs mounts without a bounded nonzero size.
pub fn check_tmpfs_unbounded(name: &str, service: &Service, _file: &ComposeFile) -> Vec<Finding> {
	let mut out = Vec::new();
	for spec in service.tmpfs.to_list() {
		let (path, options) = spec.split_once(':').unwrap_or((&spec, ""));
		if !tmpfs_size_is_bounded(options) {
			out.push(finding(
				name,
				"tmpfs_unbounded",
				&format!("tmpfs {path} has no size limit: set size="),
			));
		}
	}
	for mount in &service.volumes {
		let (target, bounded) = match mount {
			VolumeMount::Long {
				volume_type: VolumeType::Tmpfs,
				target,
				tmpfs,
				..
			} => (
				target.as_str(),
				tmpfs.as_ref().and_then(|v| v.size).is_some_and(|n| n > 0),
			),
			_ => continue,
		};
		if !bounded {
			out.push(finding(
				name,
				"tmpfs_unbounded",
				&format!("tmpfs {target} has no size limit: set size="),
			));
		}
	}
	out
}

/// Finds writable mounts missing any of `noexec`, `nosuid`, or `nodev`.
pub fn check_mount_missing_hardening(
	name: &str,
	service: &Service,
	_file: &ComposeFile,
) -> Vec<Finding> {
	let mut out = Vec::new();
	for spec in service.tmpfs.to_list() {
		let (target, options) = spec.split_once(':').unwrap_or((&spec, ""));
		let missing = missing_hardening(options.split(',').map(str::trim));
		if !missing.is_empty() {
			out.push(finding(
				name,
				"mount_missing_hardening",
				&format!(
					"mount {target} is writable and lacks {}",
					missing.join(", ")
				),
			));
		}
	}
	for mount in &service.volumes {
		let Some((target, options, readonly, extra)) = mount_details(mount) else {
			continue;
		};
		if readonly || options.iter().any(|o| matches!(*o, "ro" | "readonly")) {
			continue;
		}
		let missing = missing_hardening(
			options
				.iter()
				.copied()
				.chain(extra.iter().map(String::as_str)),
		);
		if !missing.is_empty() {
			out.push(finding(
				name,
				"mount_missing_hardening",
				&format!(
					"mount {target} is writable and lacks {}",
					missing.join(", ")
				),
			));
		}
	}
	out
}

/// Returns the hardening names absent from an option iterator.
fn missing_hardening<'a>(options: impl Iterator<Item = &'a str>) -> Vec<&'static str> {
	let (mut noexec, mut nosuid, mut nodev) = (false, true, true);
	for option in options {
		match option {
			"exec" => noexec = false,
			"noexec" => noexec = true,
			"suid" => nosuid = false,
			"nosuid" => nosuid = true,
			"dev" => nodev = false,
			"nodev" => nodev = true,
			_ => {}
		}
	}
	[(noexec, "noexec"), (nosuid, "nosuid"), (nodev, "nodev")]
		.into_iter()
		.filter_map(|(set, name)| (!set).then_some(name))
		.collect()
}

/// Reports whether the options set a positive size. The last `size=` wins, as
/// it does for the engine. A size is either a percentage of memory or a byte
/// count with the suffixes `parse_memory` reads (`b`, `k`, `m`, `g`, `t`, `p`,
/// with the `i` and `b` spellings), so `1024b` and `64MiB` are bounded and
/// `0` or a missing number is not.
fn tmpfs_size_is_bounded(options: &str) -> bool {
	options
		.split(',')
		.filter_map(|o| o.trim().strip_prefix("size="))
		.next_back()
		.is_some_and(|size| {
			let size = size.trim();
			match size.strip_suffix('%') {
				Some(percent) => {
					!percent.is_empty()
						&& percent.bytes().all(|b| b.is_ascii_digit())
						&& percent.parse::<u64>().is_ok_and(|n| n > 0)
				}
				None => podup::size::parse_memory(size).is_some_and(|bytes| bytes > 0),
			}
		})
}

/// Extracts the target, options and read-only state of a supported mount.
fn mount_details(mount: &VolumeMount) -> Option<(&str, Vec<&str>, bool, Vec<String>)> {
	match mount {
		VolumeMount::Short(spec) => {
			let (_source, target, opts) =
				super::super::check_sensitive_bind::split_short_volume_spec(spec);
			let options = opts.split(',').map(str::trim).collect();
			Some((target, options, false, vec![]))
		}
		VolumeMount::Long {
			volume_type,
			target,
			read_only,
			volume,
			..
		} => {
			if !matches!(
				volume_type,
				VolumeType::Volume | VolumeType::Bind | VolumeType::Tmpfs
			) {
				return None;
			}
			let mut extra = Vec::new();
			if let Some(v) = volume {
				if v.noexec == Some(true) {
					extra.push("noexec".into())
				}
				if v.nosuid == Some(true) {
					extra.push("nosuid".into())
				}
				if v.nodev == Some(true) {
					extra.push("nodev".into())
				}
			}
			Some((target, vec![], read_only.unwrap_or(false), extra))
		}
	}
}
