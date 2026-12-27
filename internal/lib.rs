//! The library target behind the `podup` command: compose parsing, variable
//! substitution, topological ordering, and the async engine that drives
//! container lifecycle through Podman's native libpod REST API over a Unix
//! socket or Windows named pipe.
//!
//! It is internal code, not a product. podup is consumed as a program: other
//! products install it and run the `podup` binary, and nothing outside this
//! repository links this crate. Its items can change in any release; the
//! supported interface is the command line (commands, flags, exit codes and
//! `--format json` output).

// `unsafe` is denied crate-wide; the few modules that need libc FFI opt back in
// locally with `#![allow(unsafe_code)]` and a soundness comment per block, so a
// new `unsafe` block elsewhere fails the build.
#![deny(unsafe_code)]
// Every public item carries a doc comment (the organisation's style standard),
// and denying missing docs keeps that true without anyone having to notice it
// a year later. Turned on at 35 outstanding items; it is cheap to adopt at that
// size and expensive at three hundred.
#![deny(missing_docs)]
// The output of the binary goes through the writer in `podup::ui`, which
// decides what a closed pipe means. A direct `println!` panics instead, and
// Rust ignores SIGPIPE, so a reader that closed the pipe early used to reach
// the panic hook in `main` as a crash. The rule is denied here, in the crate
// that ships, and left off in the test build, where a panic in a test is the
// test failing loudly.
#![cfg_attr(not(test), deny(clippy::disallowed_macros))]

// One folder per concern. Each module the rest of the crate (or a consumer of
// the library) reaches by name is re-exported from here under that name, so
// moving a module between folders never changes a path.
mod backends;
mod connection;
mod errors;
mod parsing;
/// Terminal colour/styling, honouring `--ansi`, `NO_COLOR`, and TTY detection.
pub mod ui;
/// Secure self-update for the `podup` binary (signature-verified release fetch).
#[cfg(feature = "update")]
pub mod update;

pub use backends::autostart;
pub(crate) use backends::engine;
pub use backends::quadlet;
pub(crate) use connection::libpod;
pub use connection::podman;
pub use parsing::compose;
use parsing::input;
pub use parsing::substitute;
use parsing::values;

pub(crate) use errors::error;
#[doc(hidden)]
pub use errors::service_hint;
pub use input::env_file;
pub(crate) use input::{dotenv, filesystem, host_path, text_encoding};
pub use values::{ports, size};
pub(crate) use values::{timestamp, units};

/// Compose entry points: the parser variants and service-ordering helpers,
/// re-exported at the crate root for callers.
pub use compose::{
	parse_file_with_env_files, parse_files_with_env_files, parse_files_with_env_files_interp,
	parse_files_with_env_files_interp_in, parse_str, parse_str_raw, resolve_levels, resolve_order,
	validate_config, validate_config_uninterpolated, warn_unscheduled_jobs,
};
/// The lifecycle `Engine` and its per-command option/override types, plus the
/// project-name/listing helpers: the surface a CLI drives compose operations
/// through.
pub use engine::{
	check_egress_events, is_safe_project_name, list_projects, list_projects_filtered,
	resolve_image_digests, resolve_network_name, retain_active_profiles,
	retain_active_profiles_with_targets, retain_up_scope, surface_host_modes,
	validate_stop_timeout, AttachOptions, AttachOutcome, AttachSummary, BuildOptions,
	CommitOptions, ContainerSnapshot, CpOptions, Engine, EventsOptions, ExecOptions, ImageFormat,
	ImagesOptions, LogsDisplay, LogsOptions, LsOptions, ProjectLock, PsDisplayOptions,
	PsFilterOptions, PsOptions, PullOptions, PushOptions, RunOptions, RunOverrides, StatsOptions,
	VolumesDisplayOptions, VolumesOptions, DEFAULT_LOG_TAIL,
};
/// The image reference a service runs: its `image:`, or for a build-only service
/// the tag the build step gives it (`{project}-{service}:latest`).
/// `config --images` prints this, and it is the same rule `up` and `build` apply, so
/// the listing names the image that will exist. `None` for a service with neither.
pub fn service_image_name(
	project: &str,
	service_name: &str,
	service: &compose::types::Service,
) -> Option<String> {
	match (&service.image, &service.build) {
		(Some(image), _) => Some(image.clone()),
		(None, Some(_)) => Some(engine::build::primary_build_tag(
			project,
			service_name,
			None,
		)),
		(None, None) => None,
	}
}
/// The named volumes a service mounts, as the compose keys it wrote (an
/// anonymous volume has the empty string). `config --volumes` uses it to list
/// only the volumes some service actually refers to.
pub fn service_named_volume_refs(service: &compose::types::Service) -> Vec<String> {
	engine::volume_mounts::named_volume_refs(service)
}
/// Return the runtime value of `security_opt`'s `no-new-privileges` key:
/// `Some(true)` when the engine will apply it, `Some(false)` when an entry
/// explicitly disables it, `None` when no entry matched. Surfaced for the
/// audit module, which must read the resolved value rather than the
/// compose-side text (`#1743`).
pub fn effective_no_new_privileges(service: &crate::compose::types::Service) -> Option<bool> {
	crate::engine::container::parse_security_opts(service).no_new_privileges
}
/// The keys the hardened profile filled in on `service`, with the value each
/// one got. Empty for a service that does not use the profile.
///
/// The `config` command prints one line per entry, so the operator can see
/// which values the profile decided and which ones the file wrote. Exists
/// for the podup binary; not a supported library interface.
#[doc(hidden)]
pub fn profile_fills(service: &crate::compose::types::Service) -> &[(String, String)] {
	service.profile_fills()
}
/// Ports the parse-time port-exposure warning would flag: every entry
/// the engine sees as published without an explicit host IP, so the
/// bind falls on every interface. Each tuple is `(service_name,
/// host_port_label)`; `host_port_label` is the operator-visible port
/// (a single number for `8080:80`, a range string for `published:
/// "8080-8090"`). Surfaced for the audit module so its
/// `port_published_on_all_interfaces` check is the same notion
/// `up`/`config` use rather than a divergent second opinion (`#1835`).
pub fn ports_published_on_all_interfaces(
	file: &crate::compose::types::ComposeFile,
) -> Vec<(String, String)> {
	crate::compose::diagnostics::ports_published_on_all_interfaces(file)
		.into_iter()
		.map(|e| (e.service, e.host))
		.collect()
}
/// Ports published with an explicit wildcard host IP (`0.0.0.0` or
/// `::`). Same tuple shape as
/// [`ports_published_on_all_interfaces`] and the same per-mapping
/// counting, but the inverse predicate: this one fires on the IP-typed
/// wildcard, not on "no IP given", so a compose file can fire both
/// checks on different mappings but never on the same one (`#1881`).
pub fn ports_published_on_wildcard(
	file: &crate::compose::types::ComposeFile,
) -> Vec<(String, String)> {
	crate::compose::diagnostics::ports_published_on_wildcard(file)
		.into_iter()
		.map(|e| (e.service, e.host))
		.collect()
}
/// The same predicate as [`ports_published_on_all_interfaces`], scoped to one
/// container instead of to the whole file. The audit walks containers that
/// are not services of the file: an init step publishes ports of its own,
/// and its name is the one the audit reports it under.
pub fn ports_published_on_all_interfaces_in(
	service_name: &str,
	service: &crate::compose::types::Service,
) -> Vec<(String, String)> {
	crate::compose::diagnostics::ports_published_on_all_interfaces_in(service_name, service)
		.into_iter()
		.map(|e| (e.service, e.host))
		.collect()
}
/// The same predicate as [`ports_published_on_wildcard`], scoped to one
/// container instead of to the whole file. Companion of
/// [`ports_published_on_all_interfaces_in`].
pub fn ports_published_on_wildcard_in(
	service_name: &str,
	service: &crate::compose::types::Service,
) -> Vec<(String, String)> {
	crate::compose::diagnostics::ports_published_on_wildcard_in(service_name, service)
		.into_iter()
		.map(|e| (e.service, e.host))
		.collect()
}
/// The memory cap the engine will forward into `LinuxMemory.limit`, in
/// bytes. Top-level `mem_limit:` wins; the modern
/// `deploy.resources.limits.memory:` block only fills in a value the
/// top level left unset. An unparseable value is `None`; the literal
/// `"-1"` is forwarded verbatim as Podman's "no cap" sentinel.
///
/// Exists for the podup binary's `audit` command, so its
/// `no_memory_limit` and `swap_unbounded` checks read the same value
/// the engine will build. Not part of the library's supported public
/// surface (`#1894`).
#[doc(hidden)]
pub fn effective_memory_limit(service: &crate::compose::types::Service) -> Option<i64> {
	crate::engine::effective_memory_limit(service)
}
/// The PID cap the engine forwards into `LinuxPids.limit`. Top-level
/// `pids_limit` wins over deploy, including the unlimited sentinel `-1`.
/// Shared with the binary's audit; not a supported library interface.
#[doc(hidden)]
pub fn effective_pids_limit(service: &crate::compose::types::Service) -> Option<i64> {
	crate::engine::effective_pids_limit(service)
}
/// The host path a bind or `file:` source names, as the engine resolves it:
/// a leading `~` expanded to the home directory, a relative path joined to
/// `base_dir`. Shared with the binary's audit; not a supported library
/// interface.
#[doc(hidden)]
pub fn resolve_bind_source(src: &str, base_dir: &std::path::Path) -> String {
	crate::engine::container::resolve_bind_source(src, base_dir)
}
/// The length of the Windows drive prefix that opens a short-form volume entry
/// (`C:` or `\\?\C:`), or 0. The engine and the binary's audit read entries
/// through this one rule. Not a supported library interface.
#[doc(hidden)]
pub fn volume_drive_prefix_len(entry: &str) -> usize {
	crate::host_path::volume_drive_len(entry)
}
/// The canonical path of `path` in the plain form podup shows and stores
/// (`C:\work`, not the verbatim `\\?\C:\work`). Shared with the binary;
/// not a supported library interface.
#[doc(hidden)]
pub fn shown_canonical(path: &std::path::Path) -> std::io::Result<std::path::PathBuf> {
	crate::host_path::shown_canonical(path)
}
/// [`shown_canonical`], or the path as given when it cannot be canonicalized.
#[doc(hidden)]
pub fn shown_path(path: &std::path::Path) -> std::path::PathBuf {
	crate::host_path::shown_path(path)
}
/// Whether `text` starts with a drive letter and its colon. Shared with the
/// binary's audit; not a supported library interface.
#[doc(hidden)]
pub fn has_drive_letter(text: &str) -> bool {
	crate::host_path::has_drive_letter(text)
}
/// Write the mode of every secret, config and tmpfs of a rendered `config`
/// document as text with its leading zero (`"0644"`), the spelling that reads
/// back as the same mode. Exists for the podup binary's `config` command; not
/// part of the library's supported public surface.
#[doc(hidden)]
pub fn render_modes_as_text_yaml(value: &mut serde_yaml::Value) {
	parsing::compose::types::inputs::mode_render::modes_as_text_yaml(value);
}
/// Say the notices that reading the modes of the compose file gave, each once. The
/// podup binary calls it for the commands that apply a mode or check the file.
#[doc(hidden)]
pub fn emit_mode_notices() {
	for notice in parsing::compose::types::inputs::mode::take_pending() {
		tracing::warn!("{notice}");
	}
}
/// The same for a JSON document.
#[doc(hidden)]
pub fn render_modes_as_text_json(value: &mut serde_json::Value) {
	parsing::compose::types::inputs::mode_render::modes_as_text_json(value);
}
/// The CFS CPU quota the engine will forward into `LinuxCPU.quota`, in
/// microseconds over `cpu_period` (default 100_000). `cpu_quota:` wins
/// when present, including `-1` (Docker's "unlimited" sentinel) and
/// `0`. Otherwise derived from `cpus:` (top-level first, then
/// `deploy.resources.limits.cpus:`) divided by 10_000 to convert
/// nano-CPUs to an OCI quota over the default 100ms period.
///
/// Exists for the podup binary's `audit` command, so its
/// `no_cpu_limit` check reads the same value the engine forwards into
/// the OCI spec. Not part of the library's supported public surface
/// (`#1894`).
#[doc(hidden)]
pub fn effective_cpu_quota(service: &crate::compose::types::Service) -> Option<i64> {
	crate::engine::effective_cpu_quota(service)
}
/// The crate's error type and `Result` alias, surfaced so callers handle one
/// error enum across parsing and engine calls.
pub use error::{ComposeError, Result};
/// The libpod `Client`, surfaced for callers that talk to Podman directly.
pub use libpod::Client;
/// The body type the streaming libpod methods return.
///
/// The streaming `get_stream`, `post_json_stream`, `post_empty_stream`,
/// `post_bytes_stream`, `post_stream_body`, and `post_json_stream_within`
/// methods hand back a `Response<DrivenBody>`. The wrapper drives the
/// underlying HTTP/1 connection in line with `Body::poll_frame`, so frames
/// the connection has just decoded become visible to the body poll
/// without a cross-task wake-up. Dropping the body closes the connection:
/// the streaming socket lives inside the body, not the [`Client`], so a
/// caller that abandons the stream still frees the daemon-side resource
/// (#1900).
pub use libpod::DrivenBody;
/// The libpod error type carried inside [`ComposeError::Podman`], with the
/// predicates the engine's own retry paths use.
///
/// An embedding daemon has to tell a transport fault it should retry from a
/// rejection it should not, and the only alternative to these predicates is
/// matching on the message text, which breaks silently the day libpod rewords
/// one.
pub use libpod::PodmanError;
/// Log frames as libpod delivers them, and the stream parsers that produce
/// them, for callers routing container output somewhere other than this
/// process's stdout.
pub use libpod::{parse_json_lines, parse_multiplexed, parse_raw, LogOutput};

/// Internal parsers exposed only under `test-helpers` for fuzzing and tests.
///
/// These are not part of the public API (the feature is off by default, so the
/// published crate does not expose them); they let the fuzz harness reach the
/// crate-private dotenv parser, the libpod stream framer, and the
/// container→host tar extractor.
#[cfg(feature = "test-helpers")]
pub mod fuzz_api {
	pub use crate::dotenv::{parse as dotenv_parse, parse_strict as dotenv_parse_strict};
	pub use crate::engine::copy::archive::extract_tar_guarded;
	pub use crate::libpod::types::stream::{
		parse_frame, record_stream_bytes, take_json_line, MAX_STREAM_BUF,
	};
	pub use crate::libpod::PodmanError;

	/// The `.dockerignore` matcher.
	pub use crate::engine::context::fuzz_hooks::{
		evaluate, glob_match, is_ignored, pattern_matches,
	};
	/// The whole-second interval syntax of the pull policies.
	pub fn parse_interval(value: &str) -> Option<u32> {
		crate::engine::build::fuzz_parse_interval(value)
	}
	/// The daemon's JSON response types.
	pub use crate::libpod::types::fuzz_hook::decode as libpod_json_decode;
	/// The cron to `OnCalendar=` conversion.
	pub use crate::quadlet::fuzz_hook::{convert as cron_convert, Converted as CronConverted};
	/// The self-update parsers: the version, the digest and the release tag.
	#[cfg(feature = "update")]
	pub use crate::update::fuzz_hook::{expected_digest, parse_latest_tag, parse_version, Version};

	/// The soft and hard limit a compose ulimit becomes, for `nofile`.
	pub fn ulimit_pair(soft: i64, hard: i64) -> (u64, u64) {
		crate::backends::engine::fuzz_converters::ulimit_pair(soft, hard)
	}
	/// A device cgroup rule as `(type, major, minor, access)`; `None` is a wildcard.
	pub type CgroupRule = (Option<String>, Option<i64>, Option<i64>, Option<String>);
	/// A `device_cgroup_rules` entry, or `None` when it is outside the grammar.
	pub fn device_cgroup_rule(rule: &str) -> Option<CgroupRule> {
		let r = crate::engine::container::parse_device_cgroup_rule(rule)?;
		Some((r.device_type, r.major, r.minor, r.access))
	}
	/// The short-form volume split: `(is_bind, source_or_name, destination)`.
	pub fn classify_short_volume(entry: &str) -> Option<(bool, String, String)> {
		crate::backends::engine::fuzz_converters::classify_short_volume(entry)
	}

	/// `sanitize_name`, as an owned string plus whether it returned the input
	/// untouched (`true`) or had to escape something (`false`).
	pub fn sanitize_name(s: &str) -> (String, bool) {
		let out = crate::error::sanitize_name(s);
		let borrowed = matches!(out, std::borrow::Cow::Borrowed(_));
		(out.into_owned(), borrowed)
	}
}
