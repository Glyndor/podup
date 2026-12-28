//! Error types shared by the podup engine and the command line.
//!
//! All fallible operations return [`Result<T>`], which is an alias for
//! `std::result::Result<T, ComposeError>`.

use crate::compose::types::shape::known_reason;
use std::fmt;

/// All errors produced by podup.
///
/// `#[non_exhaustive]`: new variants may be added in a minor release, so
/// downstream `match` arms must include a wildcard.
#[derive(Debug)]
#[non_exhaustive]
pub enum ComposeError {
	/// The compose YAML could not be deserialized.
	Parse(serde_yaml::Error),
	/// A referenced compose/include/extends file does not exist.
	FileNotFound(String),
	/// An underlying filesystem operation failed.
	Io(std::io::Error),
	/// The Podman libpod API returned an error or could not be reached.
	Podman(crate::libpod::PodmanError),
	/// A named service is not defined in the compose file.
	ServiceNotFound(String),
	/// `depends_on` forms a cycle, so no valid start order exists.
	CircularDependency(String),
	/// A service has neither an `image:` nor a `build:` section.
	NoImageOrBuild(String),
	/// A `${VAR}` with the `?err` modifier was required but unset.
	RequiredVarNotSet {
		/// The variable name as it appeared in the compose file, without the
		/// `${}` or the `:?` suffix.
		var: String,
		/// The author's own explanation, taken from the text after `:?` in the
		/// interpolation and interpolated like any other value. Empty when the
		/// form was bare `${VAR?}`.
		msg: String,
	},
	/// A `${…}` interpolation reference is malformed (e.g. an invalid character
	/// in the variable name, as in `${FOO BAR}` or `${FOO.BAR}`).
	InvalidSubstitution(String),
	/// A `${…}` reference uses a syntax Docker Compose does not accept: a
	/// modifier that is not one of `:-`, `-`, `:+`, `+`, `:?`, `?`, or a
	/// reference that is never closed. Carries the path of the value it was
	/// found in and the offending text, the two things Docker Compose names
	/// in its own message.
	InvalidInterpolationFormat {
		/// The path of the value in the compose document, the way Docker
		/// Compose writes it (`services.a.environment.V`). Empty when the
		/// place the reference was found in is not known.
		path: String,
		/// The offending reference, as it was written.
		template: String,
	},
	/// A service did not become healthy within its dependency wait window.
	HealthCheckTimeout(String),
	/// A `ports:` entry could not be parsed.
	InvalidPort(String),
	/// A `kill` signal is empty, malformed, or not a recognised signal
	/// name/number. Forwarding it verbatim would let libpod silently default to
	/// SIGKILL, so it is rejected up front.
	InvalidSignal(String),
	/// Image build failed (context assembly or the Podman build step).
	Build(String),
	/// Downloading an image from a registry failed. Not a build failure: the
	/// service may have no `build:` section at all.
	ImagePull(String),
	/// A `cp` (copy between a container and the host) operation failed: a missing
	/// destination directory, a non-directory path component, an unsupported
	/// endpoint, or a host-side packing/extraction error.
	Copy(String),
	/// `extends:` could not be resolved (missing file/service or a cycle).
	Extends(String),
	/// `include:` could not be resolved or merged.
	Include(String),
	/// The `watch` command failed (filesystem watch or sync action).
	Watch(String),
	/// A command run in a watched container exited with a non-zero status: the
	/// removal it was for was refused, not interrupted.
	WatchExit(String),
	/// A compose feature is recognized but unsupported on Podman/podup.
	Unsupported(String),
	/// Something the user wrote is not valid: a name that breaks the rules, a
	/// directory that is not there, a file with nothing in it. It is not a
	/// feature podup lacks, so it is printed without the `unsupported feature:`
	/// label that [`ComposeError::Unsupported`] carries.
	Invalid(String),
	/// A top-level `jobs:` entry is malformed, collides with a service, or
	/// cannot be launched the way it was asked for. The text names the job.
	Job(String),
	/// A `run` container exited; carries its non-zero exit code so the CLI can
	/// propagate it as its own process exit status.
	RunExited(i64),
	/// An init step failed; carries service and step context for direct display.
	PreStart(String),
	/// An attached `up` was ended by SIGINT or SIGTERM rather than by its
	/// streams finishing. Carried as an error only so it reaches the exit-status
	/// mapping; it is not printed, because the operator who pressed Ctrl-C does
	/// not need to be told what they just did.
	Interrupted,
	/// A stream ended when it should not have: an attached `up` whose container
	/// was still running, or an unbounded `events` feed that returned at all
	/// (#1104). Carries a short description of which, since the detail (the
	/// container, the transport error) is already warned as it happens.
	StreamTruncated(String),
	/// `port` asked for a container port the service does not publish to
	/// the host. Carries the rendered sentence, `<service> publishes no host
	/// port for <port>/<proto>`; the CLI adds its own `error:` prefix. Its own
	/// variant so the message is not filed under a feature podup lacks
	/// (`Unsupported`) or a stream that ended early (`StreamTruncated`)
	/// (#1697).
	PortNotPublished(String),
	/// The daemon reported per-interface network counters whose sum does not
	/// fit in the counter's own type, so the total `stats` reports is not a
	/// number the client can hold. Carries the container's name so the reader
	/// knows which sample it was.
	StatsOverflow(String),
	/// `podup update` (self-update) failed.
	Update(String),
	/// An `external: true` secret/config/network/volume is absent.
	ExternalNotFound(String),
	/// A service is scaled to more than one replica but publishes a fixed host
	/// port, which only one container can bind.
	ScalePortConflict {
		/// The compose key of the service, not a container name.
		service: String,
		/// The replica count that made the binding impossible; always above one.
		replicas: usize,
		/// The host ports the service pins, in the order compose declared them.
		/// Only fixed ports appear; a range or an unspecified host port cannot
		/// collide this way.
		ports: Vec<u16>,
	},
	/// A sidecar podup generated (the ingress filter or the egress proxy) did not
	/// stay up after its start. The service that depends on it stays unpublished.
	SidecarNotStarted {
		/// The container name Podman reported.
		container: String,
		/// Why it is not up, from its state.
		reason: String,
		/// The last log lines the sidecar wrote, raw; escaped when shown.
		tail: Vec<String>,
		/// The file to look at.
		hint: String,
	},
	/// A sidecar podup generated was not running within the bound.
	SidecarNotReady {
		/// The container name Podman reported.
		container: String,
		/// The bound, in seconds.
		seconds: u64,
	},
	/// A container being waited on (`up`/`start --wait`, or a `service_healthy`
	/// dependency) exited non-zero before becoming ready.
	WaitServiceExited {
		/// The container name Podman reported, replica suffix included, rather
		/// than the compose service key.
		container: String,
		/// The container's exit status. Non-zero by construction: a zero exit is
		/// not this error.
		code: i64,
	},
	/// The engine confirmed that the kernel killed the container for running
	/// out of memory while podup waited for it. An exit code of 137 alone never
	/// gives this error.
	WaitServiceOutOfMemory {
		/// The container name Podman reported, replica suffix included, rather
		/// than the compose service key.
		container: String,
		/// The container's exit status.
		code: i64,
		/// The memory limit the container was created with, in bytes, when it
		/// has one. `None` when the container was created without a limit.
		limit: Option<i64>,
	},
	/// A service requests more replicas than the configured ceiling, which would
	/// let an untrusted `deploy.replicas`/`scale:` drive unbounded container
	/// creation (host DoS).
	ReplicaLimitExceeded {
		/// The compose key of the service that asked for too many.
		service: String,
		/// The count requested, from `deploy.replicas` or `scale:`.
		replicas: usize,
		/// The ceiling in force when the request was refused.
		max: u32,
	},
	/// A container being waited on has no healthcheck and its restart policy keeps
	/// starting it again: it is in a crash loop, not running.
	WaitServiceRestarting {
		/// The container name Podman reported.
		container: String,
		/// The exit status of the last run, when the container was between two
		/// runs when it was read.
		code: Option<i64>,
		/// How many times the restart policy had started it again.
		restarts: i64,
	},
	/// `start --wait --wait-timeout` elapsed before services became healthy.
	WaitTimeout {
		/// The budget that elapsed, in whole seconds, as `--wait-timeout`
		/// received it. Not the time actually spent waiting.
		secs: u64,
	},
	/// A replica index (`--index`) does not name a replica of the service (zero,
	/// or beyond the replica count). Kept distinct from [`Self::ServiceNotFound`]
	/// so the index hint renders outside the quoted service name.
	ReplicaIndex {
		/// The compose key of the service the index was meant to address.
		service: String,
		/// The index as given. Either zero, which is never valid because
		/// replicas are numbered from one, or past the service's replica count.
		index: u32,
	},
	/// A filesystem operation failed against a known path; carries the path so the
	/// message can name the offending file (Rust's `File::create`/`open` errors
	/// drop it).
	IoPath {
		/// The path the operation was attempted against, as resolved rather than
		/// as written in the compose file.
		path: String,
		/// The underlying failure. Carried separately because Rust's own
		/// `File::create`/`open` errors drop the path.
		source: std::io::Error,
	},
	/// A service's build context could not be accessed; names the service and the
	/// resolved context path instead of a bare `io error`.
	BuildContext {
		/// The compose key of the service whose build context could not be read.
		service: String,
		/// The resolved context directory, anchored against the project
		/// directory rather than the current one.
		path: String,
		/// The underlying failure, kept so the message can name both the service
		/// and the file rather than reporting a bare io error.
		source: std::io::Error,
	},
	/// A targeted service container is not running (e.g. `exec`/`attach` against a
	/// stopped or never-created container).
	NotRunning(String),
	/// An `exec` session could not be launched. Most often the requested
	/// `--user`/`--workdir` does not resolve inside the container and the libpod
	/// exec-start stalls without returning a response head; podup bounds that wait
	/// with an exec-specific deadline and surfaces this instead of pinning the CLI
	/// for the full read timeout and then reporting a misleading socket-timeout.
	/// The string is a ready-to-print message.
	ExecFailed(String),
	/// The `-t/--timeout` shutdown grace was given an unusable value (a number
	/// below `-1`). `-1` means "wait indefinitely" (docker parity) and any
	/// non-negative value is a second count; everything else is rejected here
	/// rather than forwarded to libpod as a raw `HTTP 400`.
	InvalidTimeout(i32),
	/// An explicitly requested env file (`--env-file` or a service `env_file:`)
	/// could not be read or parsed: a missing/unreadable path or a malformed
	/// entry such as an unterminated quoted value. The string is a ready-to-print
	/// message.
	EnvFile(String),
	/// A `podup autostart` operation failed: a `systemctl --user`/`loginctl`
	/// command could not run or returned non-zero, a unit file could not be
	/// written/removed, or the requested mode is not yet available. The string is
	/// a ready-to-print message.
	Autostart(String),
	/// A `service_healthy` dependency did not become ready. Wraps the shared
	/// readiness error in an `Arc` so one poller's result can fan out to every
	/// dependent waiting on the same container (the error type is otherwise not
	/// `Clone`). Transparent: it displays as, and sources, the wrapped error.
	DependencyNotReady(std::sync::Arc<ComposeError>),
}

impl ComposeError {
	/// Peel [`Self::DependencyNotReady`] wrappers to the underlying cause.
	///
	/// The readiness fan-out wraps a poller's error so it can be shared; callers
	/// that classify an error by variant (e.g. the CLI's exit-code mapping) want
	/// the real cause, not the wrapper.
	pub fn innermost(&self) -> &ComposeError {
		let mut e = self;
		while let Self::DependencyNotReady(inner) = e {
			e = inner;
		}
		e
	}
}

/// Escape control characters (tabs, newlines, ESC, …) and bidirectional or
/// zero-width characters in an interpolated,
/// possibly-untrusted name before it reaches a terminal, so a crafted
/// service/container name cannot emit raw escape sequences. Printable characters
/// (including non-ASCII) pass through unchanged; only borrows when nothing needs
/// escaping.
pub(crate) fn sanitize_name(s: &str) -> std::borrow::Cow<'_, str> {
	use crate::ui::is_terminal_unsafe;
	if s.chars().any(is_terminal_unsafe) {
		s.chars()
			.flat_map(|c| {
				if is_terminal_unsafe(c) {
					c.escape_default().collect::<Vec<_>>()
				} else {
					vec![c]
				}
			})
			.collect::<String>()
			.into()
	} else {
		std::borrow::Cow::Borrowed(s)
	}
}

/// A memory limit as a reader reads it: whole mebibytes as `512 MiB`, and
/// anything else as the byte count it is.
///
/// Only a limit the runtime reported is ever rendered, and a limit that is not
/// a whole number of mebibytes is a number of bytes, not a fraction of one.
fn format_memory_limit(limit: i64) -> String {
	const MIB: i64 = 1024 * 1024;
	if limit % MIB == 0 {
		let mib = limit / MIB;
		format!("{mib} MiB")
	} else {
		format!("{limit} bytes")
	}
}

/// The fixed reason of a YAML refusal after a colon, or nothing. The reason
/// is a constant of the parser, so it never echoes the file.
pub(crate) fn reason_suffix(e: &serde_yaml::Error) -> String {
	e.reason()
		.map(|reason| format!(": {reason}"))
		.unwrap_or_default()
}

/// Where a value of the document is wrong and why, as
/// `services.web.ports at line 4, column 5: expected a list`. The key path is
/// the names the file gives, cleaned like any name shown; the reason is one of
/// a fixed set of texts. The value itself and a message built from it never
/// appear. `None` when the refusal is about no key and no kind (a syntax
/// error), so the caller keeps its own wording.
pub(crate) fn parse_place(e: &serde_yaml::Error) -> Option<String> {
	let path = e.path();
	let wanted = e.expected();
	if path.is_none() && wanted.is_none() {
		return None;
	}
	let mut place = String::new();
	if let Some(path) = path {
		place.push_str(&sanitize_name(&path));
	}
	if let Some(loc) = e.location() {
		if !place.is_empty() {
			place.push(' ');
		}
		place.push_str(&format!("at line {}, column {}", loc.line(), loc.column()));
	}
	let reason = known_reason(e)
		.or_else(|| e.reason())
		.map(str::to_owned)
		.or_else(|| wanted.map(|wanted| format!("expected {}", wanted.phrase())));
	Some(match reason {
		Some(reason) if place.is_empty() => reason,
		Some(reason) => format!("{place}: {reason}"),
		None => place,
	})
}

impl fmt::Display for ComposeError {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			// Report only the parser's location, never the raw `serde_yaml`
			// message: that message embeds the offending scalar verbatim (the file's
			// own content), which would echo a non-compose file pointed at with `-f`
			// straight onto stderr. Location (line/column) is enough to find the
			// problem without leaking the bytes.
			Self::Parse(e) => match (parse_place(e), e.location()) {
				(Some(place), _) => write!(f, "failed to parse compose file: {place}"),
				(None, Some(loc)) => write!(
					f,
					"failed to parse compose file at line {}, column {}{}",
					loc.line(),
					loc.column(),
					reason_suffix(e)
				),
				(None, None) => write!(f, "failed to parse compose file{}", reason_suffix(e)),
			},
			Self::FileNotFound(s) => write!(f, "compose file not found: {}", sanitize_name(s)),
			Self::Io(e) => write!(f, "io error: {e}"),
			Self::Podman(e) => write!(f, "podman error: {e}"),
			Self::ServiceNotFound(s) => write!(f, "service '{}' not found", sanitize_name(s)),
			Self::CircularDependency(s) => write!(f, "{s}"),
			Self::NoImageOrBuild(s) => {
				write!(
					f,
					"service '{}' has no image or build config",
					sanitize_name(s)
				)
			}
			Self::RequiredVarNotSet { var, msg } => {
				write!(f, "required variable '{var}' is not set: {msg}")
			}
			Self::InvalidSubstitution(s) => {
				write!(f, "invalid variable substitution: {s}")
			}
			Self::InvalidInterpolationFormat { path, template } => {
				// Both come from the compose file: escape control characters
				// and bound the length before they reach a terminal.
				let path = sanitize_name(path);
				let template = super::clip::clip_for_message(template);
				if path.is_empty() {
					write!(
						f,
						"invalid interpolation format.\nYou may need to escape any $ with \
						 another $.\n{template}"
					)
				} else {
					write!(
						f,
						"invalid interpolation format for {path}.\nYou may need to escape any \
						 $ with another $.\n{template}"
					)
				}
			}
			Self::HealthCheckTimeout(s) => {
				write!(
					f,
					"health check timeout for container '{}'",
					sanitize_name(s)
				)
			}
			Self::InvalidPort(s) => write!(f, "invalid port mapping: {s}"),
			Self::InvalidSignal(s) => write!(f, "invalid signal: {s}"),
			Self::Build(s) => write!(
				f,
				"build error: {}",
				crate::errors::redact::redact_urls_in_text(s)
			),
			Self::ImagePull(s) => write!(
				f,
				"failed to pull image {}",
				crate::errors::redact::redact_urls_in_text(s)
			),
			Self::Copy(s) => write!(f, "cp error: {s}"),
			Self::Extends(s) => write!(f, "extends error: {s}"),
			Self::Include(s) => write!(f, "include error: {s}"),
			Self::Watch(s) | Self::WatchExit(s) => write!(f, "watch error: {s}"),
			Self::Unsupported(s) => write!(f, "unsupported feature: {s}"),
			Self::Invalid(s) => write!(f, "{s}"),
			Self::Job(s) => write!(f, "job error: {s}"),
			Self::RunExited(code) => write!(f, "run container exited with code {code}"),
			Self::PreStart(message) => write!(f, "{message}"),
			Self::Interrupted => write!(f, "interrupted"),
			Self::StreamTruncated(what) => write!(f, "{what}"),
			Self::PortNotPublished(what) => write!(f, "{what}"),
			Self::StatsOverflow(name) => write!(
				f,
				"network counters for container '{}' exceed the range podup can report",
				sanitize_name(name)
			),
			Self::Update(s) => write!(f, "update error: {s}"),
			Self::ExternalNotFound(s) => write!(f, "external resource not found: {s}"),
			Self::ScalePortConflict {
				service,
				replicas,
				ports,
			} => {
				let ports = ports
					.iter()
					.map(u16::to_string)
					.collect::<Vec<_>>()
					.join(", ");
				write!(
					f,
					"service '{service}' publishes fixed host port(s) [{ports}] but is scaled to \
					 {replicas} replicas; only one container can bind a host port. Use one of:\n  \
					 - remove the host port (e.g. `- \"80\"`) so Podman assigns a random one per \
					 replica\n  - put the service behind a reverse proxy and publish only the \
					 proxy's port\n  - reduce the service to a single replica"
				)
			}
			Self::SidecarNotStarted {
				container,
				reason,
				tail,
				hint,
			} => {
				let container = sanitize_name(container);
				write!(f, "{container} did not start: {reason}")?;
				for line in tail {
					write!(f, "\n  | {}", sanitize_name(line))?;
				}
				write!(f, "\n  check {hint}")
			}
			Self::SidecarNotReady { container, seconds } => {
				let container = sanitize_name(container);
				write!(f, "{container} did not become ready in {seconds} s")
			}
			Self::WaitServiceExited { container, code } => {
				let container = sanitize_name(container);
				if *code == 137 {
					write!(f, "container '{container}' exited with code 137 (killed by SIGKILL, cause unknown) while waiting for it to be ready")
				} else {
					write!(f, "container '{container}' exited with code {code} while waiting for it to be ready")
				}
			}
			Self::WaitServiceOutOfMemory {
				container,
				code,
				limit,
			} => {
				let container = sanitize_name(container);
				match limit {
					Some(limit) if *limit > 0 => write!(
						f,
						"container '{container}' ran out of memory at its limit of {} and the kernel killed it (exit code {code}) while waiting for it to be ready; raise mem_limit, or lower what the service uses",
						format_memory_limit(*limit)
					),
					_ => write!(
						f,
						"container '{container}' ran out of memory and the kernel killed it (exit code {code}) while waiting for it to be ready; raise mem_limit, or lower what the service uses"
					),
				}
			}
			Self::WaitServiceRestarting {
				container,
				code,
				restarts,
			} => {
				write!(
					f,
					"container '{}' keeps restarting ({restarts} restart(s) so far",
					sanitize_name(container)
				)?;
				if let Some(code) = code {
					write!(f, ", last exit code {code}")?;
				}
				write!(f, "); it is not running")
			}
			Self::ReplicaLimitExceeded {
				service,
				replicas,
				max,
			} => write!(
				f,
				"service '{service}' requests {replicas} replicas, which exceeds the limit of \
				 {max}; lower the count or raise the limit with PODUP_MAX_REPLICAS"
			),
			Self::WaitTimeout { secs } => write!(
				f,
				"timed out after {secs}s waiting for services to become healthy"
			),
			Self::ReplicaIndex { service, index } => write!(
				f,
				"service '{}' has no replica {index} (replica indexes are 1-based)",
				sanitize_name(service)
			),
			Self::IoPath { path, source } => {
				write!(f, "io error: {}: {source}", sanitize_name(path))
			}
			Self::BuildContext {
				service,
				path,
				source,
			} => write!(
				f,
				"build context '{}' for service '{}': {source}",
				sanitize_name(path),
				sanitize_name(service)
			),
			Self::NotRunning(s) => write!(f, "service '{}' is not running", sanitize_name(s)),
			Self::ExecFailed(s) => write!(f, "exec failed: {s}"),
			Self::InvalidTimeout(secs) => write!(
				f,
				"invalid --timeout {secs}: use -1 to wait indefinitely or a non-negative number of seconds"
			),
			Self::EnvFile(s) => write!(f, "{s}"),
			Self::Autostart(s) => write!(f, "{s}"),
			// Transparent: the wrapper only exists to make the cause shareable.
			Self::DependencyNotReady(inner) => write!(f, "{inner}"),
		}
	}
}

impl std::error::Error for ComposeError {
	fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
		match self {
			Self::Parse(e) => Some(e),
			Self::Io(e) => Some(e),
			Self::Podman(e) => Some(e),
			Self::IoPath { source, .. } | Self::BuildContext { source, .. } => Some(source),
			Self::DependencyNotReady(inner) => Some(inner),
			_ => None,
		}
	}
}

impl From<serde_yaml::Error> for ComposeError {
	fn from(e: serde_yaml::Error) -> Self {
		Self::Parse(e)
	}
}

impl From<std::io::Error> for ComposeError {
	fn from(e: std::io::Error) -> Self {
		Self::Io(e)
	}
}

impl From<crate::libpod::PodmanError> for ComposeError {
	fn from(e: crate::libpod::PodmanError) -> Self {
		Self::Podman(e)
	}
}

/// Convenience alias for `std::result::Result<T, ComposeError>`.
pub type Result<T> = std::result::Result<T, ComposeError>;

#[cfg(test)]
#[path = "error_tests.rs"]
mod tests;
