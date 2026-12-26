//! `config` rendering: validate-only, list projections (`--services`,
//! `--volumes`, `--images`, `--profiles`, `--hash`), and the resolved compose
//! file in YAML/JSON with unset keys pruned and inline secrets redacted. Split
//! out of `startup` so each file stays within the source line limit.

use std::io::{self, Write};
use std::path::Path;

use sha2::{Digest, Sha256};

use super::config_normalize::{quote_yaml11_booleans, resolve_bind_sources};
use crate::cli::ConfigFormat;
use podup::resolve_network_name;

/// Output selectors for `config`, mirroring the mutually-exclusive `docker
/// compose config` list modes. The first set selector wins, in the order
/// services, volumes, networks, images, profiles, hash.
#[derive(Default)]
pub(crate) struct ConfigOutput {
	/// `--services`: print the service names.
	pub services: bool,
	/// `--volumes`: print the keys of the named volumes a service mounts.
	pub volumes: bool,
	/// `--networks`: print the keys of the networks a service attaches to,
	/// `default` included when a service uses the implicit one.
	pub networks: bool,
	/// `--images`: print each service's image reference.
	pub images: bool,
	/// `--profiles`: print the declared profile names.
	pub profiles: bool,
	/// `--hash`: print the config hash of all services ("*") or a comma-separated
	/// subset.
	pub hash: Option<String>,
	/// `--quiet`: validate only, print nothing.
	pub quiet: bool,
	/// `--no-interpolate`: the model still holds the text as written, so it is
	/// printed as written. Without it every `$` in a value is printed as `$$`.
	pub no_interpolate: bool,
}

/// Render `config`: validate-only (`--quiet`), a list projection (`--services`,
/// `--volumes`, `--images`, `--profiles`, `--hash`), or the resolved compose file
/// in YAML/JSON with inline secret content redacted.
///
/// The rendered bytes go through the writer in `podup::ui::print`, so a failed
/// write reaches the caller: a reader that closed the pipe ends the process
/// quietly, and any other failure is handed back so the command can fail
/// instead of printing half a document.
pub(crate) fn render_config(
	file: &podup::compose::types::ComposeFile,
	format: &ConfigFormat,
	out: &ConfigOutput,
	project: &str,
	base_dir: &Path,
) -> podup::Result<()> {
	// The render is collected before it is written, so the compose-level
	// failures (an invalid config, a value that cannot be serialised) are
	// reported without a half-written document already on stdout.
	let mut rendered = Vec::new();
	render_config_to(&mut rendered, file, format, out, project, base_dir)?;
	let mut stdout = io::stdout().lock();
	podup::ui::print::settle(stdout.write_all(&rendered)).map_err(podup::ComposeError::Io)
}

/// [`render_config`] writing to `w`. The list-projection branches
/// (`--services`, `--volumes`, `--images`, `--profiles`) print user-controlled
/// compose values directly; those lines route the value through `sanitize_cell`
/// so a malicious compose file cannot inject raw terminal escapes into the
/// operator's output, and the bytes do not survive a pipe. The `--hash` and
/// resolved-YAML/JSON branches escape differently: the hash branch is a hard
/// `SERVICE HEX` shape with the service name sanitized; the YAML/JSON branches
/// go through serde which already escapes every control character.
pub(crate) fn render_config_to<W: Write>(
	w: &mut W,
	file: &podup::compose::types::ComposeFile,
	format: &ConfigFormat,
	out: &ConfigOutput,
	project: &str,
	base_dir: &Path,
) -> podup::Result<()> {
	// Reaching here means the file parsed and merged cleanly. Run the full
	// config-time validation (non-empty services, image-or-build, service-name
	// charset, port ranges, undefined volume/network references, and an acyclic
	// dependency graph) before the `--quiet`/projection short-circuits, so
	// validate-only (`--quiet`) actually validates, matching `docker compose config`.
	// With `--no-interpolate` the values that still hold a placeholder are not
	// checked, since they cannot be resolved here.
	if out.no_interpolate {
		podup::validate_config_uninterpolated(file)?;
	} else {
		podup::validate_config(file)?;
	}
	// Surface the active host-binding / privilege-escalation modes for every
	// service at the default log level (`warn`), so CI logs picking up
	// `podup config` output see them even when the operator never ran an
	// `up`. `config` is the "show me what will happen" command, so this
	// surface is unaffected by `--no-warn` (which exists to silence the
	// per-run copy on `up`/`create`/`run`/`exec`, not this one).
	surface_host_modes(file);
	surface_profile_fills(file);
	// A job with a schedule runs only when started by hand; say so once.
	podup::warn_unscheduled_jobs(file);
	if out.quiet {
		return Ok(());
	}
	if out.services {
		for name in file.services.keys() {
			writeln!(w, "{}", podup::ui::sanitize_cell(name))?;
		}
		return Ok(());
	}
	if out.volumes {
		// Only the volumes a service mounts: one nothing refers to is dropped.
		let used: std::collections::HashSet<String> = all_services(file)
			.flat_map(podup::service_named_volume_refs)
			.collect();
		for name in file.volumes.keys().filter(|k| used.contains(*k)) {
			writeln!(w, "{}", podup::ui::sanitize_cell(name))?;
		}
		return Ok(());
	}
	if out.networks {
		// Only the networks a service attaches to, the implicit `default`
		// included; a declared network nothing uses is dropped.
		let used: std::collections::HashSet<String> = all_services(file)
			.flat_map(|svc| svc.networks.names())
			.collect();
		for name in file.networks.keys().filter(|k| used.contains(*k)) {
			writeln!(w, "{}", podup::ui::sanitize_cell(name))?;
		}
		return Ok(());
	}
	if out.images {
		let jobs = file.jobs.iter().map(|(name, job)| (name, &job.service));
		for (name, svc) in file.services.iter().chain(jobs) {
			// The same name `up` and `build` give a service without an `image:`.
			if let Some(image) = podup::service_image_name(project, name, svc) {
				writeln!(w, "{}", podup::ui::sanitize_cell(&image))?;
			}
		}
		return Ok(());
	}
	if out.profiles {
		let mut profiles: std::collections::BTreeSet<&str> = std::collections::BTreeSet::new();
		for svc in file
			.services
			.values()
			.chain(file.jobs.values().map(|job| &job.service))
		{
			for p in &svc.profiles {
				profiles.insert(p.as_str());
			}
		}
		for p in profiles {
			writeln!(w, "{}", podup::ui::sanitize_cell(p))?;
		}
		return Ok(());
	}
	if let Some(selector) = &out.hash {
		return render_config_hash_to(w, file, selector);
	}
	let mut redacted = file.clone();
	// Surface the resolved project name in the rendered output, like
	// `docker compose config`, rather than the file's literal `name:` (or none).
	redacted.name = Some(project.to_string());
	// Stamp each declared network with the name podup will actually create:
	// `<project>_<key>` by default, or an explicit `name:` / an `external: true`
	// network's own key. Without this, `config` left `default:` as `null` while
	// `up` created `<project>_default`, so a reader of `config` could not tell
	// what the next `up` would do. The resolution rule is the same `up` uses:
	// sharing the function keeps the two views from drifting.
	inject_resolved_network_names(&mut redacted, project);
	// A bare volume has nothing to print, so it vanished and the output no
	// longer declared what its services mount. Name it like `up` will.
	super::config_volumes::inject_resolved_volume_names(&mut redacted, project);
	// Don't echo keys the diagnostics pass warned were ignored: the rendered
	// config should reflect what podup actually applies, and re-feeding it must
	// not re-trigger the same warning. `x-*` extensions are kept.
	redacted.strip_ignored_unknown_keys();
	// Resolve relative bind-mount sources to absolute paths against the project
	// directory, like `docker compose config`. Runtime mounting is unaffected;
	// this only normalizes the rendered output.
	resolve_bind_sources(&mut redacted, base_dir);
	redacted.redact_inline_content();
	let rendered = match format {
		ConfigFormat::Json => {
			let mut v = serde_json::to_value(&redacted).map_err(|e| {
				podup::ComposeError::Unsupported(format!("failed to render config as JSON: {e}"))
			})?;
			podup::render_modes_as_text_json(&mut v);
			prune_json_nulls(&mut v);
			if !out.no_interpolate {
				super::config_dollar::escape_json(&mut v);
			}
			let json = serde_json::to_string_pretty(&v).map_err(|e| {
				podup::ComposeError::Unsupported(format!("failed to render config as JSON: {e}"))
			})?;
			podup::ui::escape_json(&json).into_owned()
		}
		ConfigFormat::Yaml => {
			let mut v: serde_yaml::Value =
				serde_yaml::to_value(&redacted).map_err(podup::ComposeError::Parse)?;
			podup::render_modes_as_text_yaml(&mut v);
			prune_yaml_nulls(&mut v);
			if !out.no_interpolate {
				super::config_dollar::escape_yaml(&mut v);
			}
			super::control_escape::mark_yaml_unsafe(&mut v);
			let yaml = serde_yaml::to_string(&v).map_err(podup::ComposeError::Parse)?;
			let yaml = super::control_escape::unmark_yaml(&yaml);
			// yaml_serde emits YAML 1.2, where `yes`/`no`/`on`/`off` are plain
			// strings and stay unquoted. A strict YAML 1.1 reader (docker compose's
			// emitter among them) would misread those as booleans, so quote any
			// string scalar that looks like a YAML 1.1 boolean to match.
			quote_yaml11_booleans(&yaml)
		}
	};
	writeln!(w, "{rendered}")?;
	Ok(())
}

/// Every service and every job's service, the set a reference can come from.
fn all_services(
	file: &podup::compose::types::ComposeFile,
) -> impl Iterator<Item = &podup::compose::types::Service> {
	file.services
		.values()
		.chain(file.jobs.values().map(|job| &job.service))
}

/// SHA-256 of a service's resolved configuration, hex-encoded. Used by
/// `config --hash` so a deploy pipeline can detect a changed service. Pure so it
/// is unit-tested.
pub(super) fn service_config_hash(svc: &podup::compose::types::Service) -> podup::Result<String> {
	// Not `unwrap_or_default()`: an empty vec hashes to the SHA-256 of the empty
	// string, which looks like a perfectly stable hash. A deploy pipeline keyed
	// on `config --hash` would quietly stop noticing that the service changed.
	let value = serde_json::to_value(svc)
		.map_err(|e| podup::ComposeError::Build(format!("could not hash service config: {e}")))?;
	// The service holds hash maps, whose iteration order changes from one run to
	// the next; hashing them as they come made the same file print different
	// hashes. Sort every object by key first.
	let json = serde_json::to_vec(&sorted_keys(value))
		.map_err(|e| podup::ComposeError::Build(format!("could not hash service config: {e}")))?;
	let hash = Sha256::digest(&json)
		.iter()
		.map(|b| format!("{b:02x}"))
		.collect();
	Ok(hash)
}

/// `value` with the keys of every object in sorted order.
fn sorted_keys(value: serde_json::Value) -> serde_json::Value {
	use serde_json::Value;
	match value {
		Value::Object(map) => {
			let sorted: std::collections::BTreeMap<String, Value> =
				map.into_iter().map(|(k, v)| (k, sorted_keys(v))).collect();
			Value::Object(sorted.into_iter().collect())
		}
		Value::Array(items) => Value::Array(items.into_iter().map(sorted_keys).collect()),
		other => other,
	}
}

/// `config --hash`: print `SERVICE HASH` for all services ("*") or the given
/// comma-separated subset (an unknown service name is an error). Writing
/// only the service name is sanitized; the hash is a 64-character hex
/// string we control and needs no escaping.
fn render_config_hash_to<W: Write>(
	w: &mut W,
	file: &podup::compose::types::ComposeFile,
	selector: &str,
) -> podup::Result<()> {
	let names: Vec<String> = if selector == "*" {
		file.services.keys().cloned().collect()
	} else {
		selector
			.split(',')
			.map(|s| s.trim().to_string())
			.filter(|s| !s.is_empty())
			.collect()
	};
	// Every name is checked and hashed before a line is written: an unknown
	// name used to fail after the lines for the names before it had gone to
	// stdout, leaving a partial answer behind an error.
	let mut lines = Vec::with_capacity(names.len());
	for name in names {
		let svc = file
			.services
			.get(&name)
			.ok_or_else(|| podup::ComposeError::ServiceNotFound(name.clone()))?;
		lines.push(format!(
			"{} {}",
			podup::ui::sanitize_cell(&name),
			service_config_hash(svc)?
		));
	}
	for line in lines {
		writeln!(w, "{line}")?;
	}
	Ok(())
}

/// Stamp each declared network with the name podup will create at `up` time,
/// so `config` shows `<project>_default` (or whatever the resolved name is)
/// instead of `null`. `file.networks` keeps the same shape (`Some`/`None`),
/// and a network that already had an explicit `name:` keeps it; this only
/// fills in the absent case so the two views cannot drift.
///
/// The resolution rule is `Engine::resolve_network_name`, called the same way
/// `up` calls it. Sharing the function is the point: a copy of the rule in this
/// module would silently disagree the day someone adds a fourth branch.
pub(super) fn inject_resolved_network_names(
	file: &mut podup::compose::types::ComposeFile,
	project: &str,
) {
	// Resolve every name against an immutable borrow of the file first, then
	// apply under a mutable borrow: `resolve_network_name` reads the file via
	// shared refs while the loop mutates each network slot.
	let resolved: Vec<(String, String)> = file
		.networks
		.keys()
		.map(|k| (k.clone(), resolve_network_name(k, file, project)))
		.collect();
	for (key, name) in resolved {
		if let Some(slot) = file.networks.get_mut(&key) {
			let cfg = slot.get_or_insert_with(Default::default);
			// `external: true` resolves to the bare key (no project prefix);
			// an explicit `name:` already pins it. Either way, leave the user's
			// value alone, since only the implicit-default case writes a name.
			let user_named = cfg.name.is_some();
			let external = cfg.external.unwrap_or(false);
			if !user_named && !external {
				cfg.name = Some(name);
			}
		}
	}
}

/// Drop unset keys from a JSON value so `config` output omits them (like
/// `docker compose config`) instead of a wall of `field: null` and empty
/// `field: {}` sections. Recurses first so a section that becomes empty once its
/// own nulls are dropped is itself dropped.
pub(super) fn prune_json_nulls(v: &mut serde_json::Value) {
	prune_json(v, false);
}

/// `preserve_nulls` keeps null leaves at the current mapping level. It is set for
/// the value under an `environment:` key so a map-form host-passthrough var
/// (`MYVAR:` → null) is not stripped from the output: it is forwarded at runtime,
/// so `config` must show it, matching docker compose (which never drops the key).
///
/// It is set for `networks:` for the same reason: a null value there means
/// "attach with default options", not "nothing". Dropping it removed a network
/// the service is genuinely on, visible once merging could produce a map mixing
/// a configured network with a bare one (#1078).
fn prune_json(v: &mut serde_json::Value, preserve_nulls: bool) {
	match v {
		serde_json::Value::Object(map) => {
			for (k, val) in map.iter_mut() {
				prune_json(val, k == "environment" || k == "networks");
			}
			if !preserve_nulls {
				map.retain(|_, val| !is_empty_json(val));
			}
		}
		serde_json::Value::Array(arr) => {
			for val in arr.iter_mut() {
				prune_json(val, false);
			}
		}
		_ => {}
	}
}

fn is_empty_json(v: &serde_json::Value) -> bool {
	match v {
		serde_json::Value::Null => true,
		serde_json::Value::Object(m) => m.is_empty(),
		// An empty array is kept: an explicit `command: []`/`entrypoint: []`
		// overrides the image's value, so dropping it would change meaning.
		_ => false,
	}
}

/// The YAML counterpart of [`prune_json_nulls`].
pub(super) fn prune_yaml_nulls(v: &mut serde_yaml::Value) {
	prune_yaml(v, false);
}

/// YAML counterpart of [`prune_json`]; `preserve_nulls` exempts an
/// `environment:` map's null (host-passthrough) values from being dropped.
fn prune_yaml(v: &mut serde_yaml::Value, preserve_nulls: bool) {
	match v {
		serde_yaml::Value::Mapping(map) => {
			for (k, val) in map.iter_mut() {
				let child_preserve = matches!(k.as_str(), Some("environment" | "networks"));
				prune_yaml(val, child_preserve);
			}
			if !preserve_nulls {
				let drop: Vec<serde_yaml::Value> = map
					.iter()
					.filter(|(_, val)| is_empty_yaml(val))
					.map(|(k, _)| k.clone())
					.collect();
				for k in drop {
					map.remove(&k);
				}
			}
		}
		serde_yaml::Value::Sequence(seq) => {
			for val in seq.iter_mut() {
				prune_yaml(val, false);
			}
		}
		_ => {}
	}
}

fn is_empty_yaml(v: &serde_yaml::Value) -> bool {
	match v {
		serde_yaml::Value::Null => true,
		serde_yaml::Value::Mapping(m) => m.is_empty(),
		// Keep empty sequences: an explicit `command: []`/`entrypoint: []`
		// overrides the image's value, so dropping it would change meaning.
		_ => false,
	}
}

/// Walk every service and emit one `tracing::warn!` per active host-binding
/// mode. The warning is the same line the live `up` engine emits, so an
/// operator reading `config` output before running `up` sees the same set of
/// flags. `config` does not honour `--no-warn` for this surface: the whole
/// point of the command is to surface what is about to run.
fn surface_host_modes(file: &podup::compose::types::ComposeFile) {
	podup::surface_host_modes(file);
}

/// Say every key the hardened profile filled, one line per key, naming the
/// service, the key and the value.
///
/// The lines go to stderr with the rest of `config`'s warnings, so the
/// resolved document on stdout stays a document. A service that does not
/// use the profile prints nothing.
fn surface_profile_fills(file: &podup::compose::types::ComposeFile) {
	let jobs = file.jobs.iter().map(|(name, job)| (name, &job.service));
	for (name, service) in file.services.iter().chain(jobs) {
		for (key, value) in podup::profile_fills(service) {
			tracing::warn!(
				"service '{}': x-podup-profile filled {key}: {value}",
				podup::ui::sanitize_cell(name)
			);
		}
	}
}
