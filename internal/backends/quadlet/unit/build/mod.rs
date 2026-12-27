//! Build the `.build` unit for a service that declares a `build:` block.
//!
//! Quadlet's `.build` unit type (a `[Build]` section) tells the systemd
//! generator to build the image before the `.container` unit that consumes it
//! runs. The container references the result via `Image=<stem>.build`.

use std::path::Path;

use indexmap::IndexMap;

use crate::compose::types::{BuildConfig, SecretConfig, Service};

use super::{
	collect_build_warnings, owner_marker, sorted_label_pairs, unit_stem, QuadletUnit, Section,
};

mod fields;

/// Resolve a compose build `context` to an absolute `SetWorkingDirectory` value.
///
/// The systemd generator runs a `.build` unit with no working directory of its
/// own, resolving a relative `SetWorkingDirectory` against the unit file's own
/// directory (`~/.config/containers/systemd`), where there is no Dockerfile. So
/// the context, which compose interprets relative to the compose file, must be
/// made absolute against that base directory here.
///
/// The rule is not specific to a build context: every compose-relative path a
/// generated unit carries needs it, which is why the resolution itself lives in
/// [`abs_against`].
fn abs_context(base_dir: &Path, context: &str) -> String {
	// A remote context (`https://…`, `git://…`, `git@host:…`) names a repository,
	// not a directory under the compose file; joined to the base directory it
	// became `/base/https://…`, a path that does not exist.
	if context.contains("://") || context.starts_with("git@") {
		return context.to_string();
	}
	super::abs_against(base_dir, context)
}

/// The `.build` unit file name for a service, e.g. `proj-web.build`. The
/// container unit points its `Image=` at this so Quadlet builds then runs; the
/// stem is project-prefixed so two projects' build units do not clobber each
/// other in the shared systemd directory.
pub(crate) fn build_unit_filename(project: &str, name: &str) -> String {
	format!("{}.build", unit_stem(project, name))
}

/// The image tag a `.build` unit will register once it runs, and that a
/// prebuilt-mode container unit then names as its `Image=`: the service's own
/// `image:` when set, else `<project>-<service>`. Both the standard and the
/// prebuilt `.container` paths need the same tag, so the resolution lives
/// here and both call it.
pub(crate) fn build_image_tag(service: &Service, project: &str, name: &str) -> String {
	service
		.image
		.clone()
		.unwrap_or_else(|| format!("{project}-{name}"))
}

/// Make a build tag safe to be the `Image=` of a prebuilt container unit:
/// prefix `localhost/` when the tag has no registry part, leave a fully
/// qualified one untouched.
///
/// The build step stores what `podman build -t <tag>` ran against. A bare
/// tag like `alpine` lands as `localhost/alpine:latest` in the local
/// store, but `podman run --pull never <tag>` resolves short names against
/// the configured registry search list first, so with
/// `docker.io/library/alpine:latest` also in the store it runs that image
/// instead of the one just built. Pinning `localhost/` names the built
/// image exactly. The split is on the FIRST `/`: the
/// part before it is the registry only when it contains `.` (a hostname)
/// or `:` (a port) or is exactly `localhost`. Everything else is a
/// user/repo path on Docker Hub and must be re-prefixed to keep it local.
pub(crate) fn qualify_local_image_tag(tag: &str) -> String {
	match tag.split_once('/') {
		Some((registry, _))
			if registry == "localhost" || registry.contains('.') || registry.contains(':') =>
		{
			tag.to_string()
		}
		_ => format!("localhost/{tag}"),
	}
}

/// Whether `service` yields a `.build` unit: it declares `build:` and that
/// build is expressible as Quadlet (an inline Dockerfile is not). Used by the
/// container unit to decide whether `Image=` should reference the `.build`.
pub(crate) fn emits_build_unit(service: &Service) -> bool {
	match &service.build {
		None => false,
		Some(BuildConfig::Context(_)) => true,
		Some(BuildConfig::Config {
			dockerfile_inline, ..
		}) => dockerfile_inline.is_none(),
	}
}

/// The warning for a service scaled to zero whose build image another running
/// service names. The export writes no `.build` unit for the zero-replica
/// service, so nothing builds that image, and the other service would not start
/// without it. `None` when no such service exists.
pub(crate) fn zero_replica_build_warning(
	name: &str,
	project: &str,
	service: &Service,
	services: &IndexMap<String, Service>,
) -> Option<String> {
	service.build.as_ref()?;
	let tag = build_image_tag(service, project, name);
	let (user, _) = services.iter().find(|(_, other)| {
		other.build.is_none()
			&& other.image.as_deref() == Some(tag.as_str())
			&& crate::engine::declared_replicas(other) != 0
	})?;
	Some(format!(
		"{name}: scale/replicas is 0, so its build of image '{tag}' is not exported; {user} runs \
		 that image and the export does not build it, so build it before starting {user}"
	))
}

/// Build the `.build` unit for `service`, or `None` when the service has no
/// `build:` block or its build can't be expressed as a Quadlet `.build` unit
/// (an inline Dockerfile, which Quadlet does not support; a warning is pushed).
///
/// `ImageTag=` is the service's `image:` when set, else `<project>-<service>`,
/// so the generated container's `Image=<stem>.build` resolves to a concrete tag.
///
/// `secrets` is the compose file's top-level `secrets:` section, needed to
/// resolve a `build.secrets` entry to the file `podman build --secret`
/// reads it from.
pub(crate) fn build_unit(
	name: &str,
	project: &str,
	service: &Service,
	base_dir: &Path,
	secrets: &IndexMap<String, SecretConfig>,
	warnings: &mut Vec<String>,
) -> Option<QuadletUnit> {
	let build = service.build.as_ref()?;

	let mut section = Section::new("Build");

	let image_tag = super::build::build_image_tag(service, project, name);
	section.add("ImageTag", image_tag);

	match build {
		BuildConfig::Context(context) => {
			section.add("SetWorkingDirectory", abs_context(base_dir, context));
		}
		BuildConfig::Config {
			context,
			dockerfile,
			dockerfile_inline,
			args,
			target,
			labels,
			network,
			..
		} => {
			if dockerfile_inline.is_some() {
				// Quadlet has no inline-Dockerfile equivalent; emitting a `.build`
				// without the source would build the wrong thing. Skip and warn.
				warnings.push(format!(
					"{name}: build.dockerfile_inline has no Quadlet `.build` equivalent; \
					 no .build unit emitted; build the image first and set `image`"
				));
				return None;
			}
			section.add(
				"SetWorkingDirectory",
				abs_context(base_dir, context.as_deref().unwrap_or(".")),
			);
			if let Some(df) = dockerfile {
				section.add("File", df.clone());
			}
			if let Some(t) = target {
				section.add("Target", t.clone());
			}
			if let Some(net) = network {
				section.add("Network", net.clone());
			}
			let mut build_args: Vec<(String, Option<String>)> = args.to_map().into_iter().collect();
			build_args.sort_by(|a, b| a.0.cmp(&b.0));
			for (key, val) in build_args {
				// An empty key would render as a bare `BuildArg=`, which resets the
				// list instead of adding an argument. A key with no value is
				// forwarded as `--build-arg KEY`, which takes the value from the
				// environment of the build.
				if key.is_empty() {
					continue;
				}
				match val {
					Some(v) => {
						section.add_native("BuildArg", "--build-arg ", &format!("{key}={v}"))
					}
					None => section.add_native("BuildArg", "--build-arg ", &key),
				}
			}
			for (key, val) in sorted_label_pairs(labels.to_map()) {
				section.add("Label", format!("{key}={val}"));
			}
		}
	}

	// The compose `build:` fields the match above did not write: the ones
	// with a `[Build]` key of their own, and the ones that go through
	// `PodmanArgs=` as the `podman build` flag they stand for.
	fields::emit_build_fields(name, build, base_dir, secrets, &mut section, warnings);
	collect_build_warnings(name, build, warnings);

	// Ownership label, mirroring every other generated unit.
	section.add("Label", format!("podup.project={project}"));

	// The unforgeable ownership marker comes first, as its own comment line;
	// see `owner_marker` for why it must stay separate from the `Label=` line.
	let mut contents = owner_marker(project);
	contents.push_str(&section.render());

	Some(QuadletUnit {
		filename: build_unit_filename(project, name),
		contents,
	})
}

// Unix-gated: the asserted paths are POSIX (separators and `/`-absolute), so the
// values differ on Windows. `abs_context` itself is cross-platform; only the
// literal expectations are Unix-specific.
#[cfg(all(test, unix))]
#[path = "mod_tests.rs"]
mod tests;
