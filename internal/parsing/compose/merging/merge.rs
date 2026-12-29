//! YAML merge-key (`<<:`) and anchor resolution ahead of typing a compose file.
//!
//! serde's tolerance of a merge key depends on the type behind it, so the tags
//! are resolved on the raw `Value` first and the merged document is what gets
//! deserialized; the type never sees a `<<:` key.

use crate::compose::types::ComposeFile;
use crate::error::Result;
use std::collections::{HashMap, HashSet};

mod guards;
mod interpolation;
mod keys;
mod line_breaks;

use guards::{guard_alias_expansion, guard_flow_depth};
use interpolation::interpolate_value;
use keys::apply_merge_keys;
use line_breaks::guard_line_breaks;

#[cfg(test)]
use guards::{count_alias_refs, MAX_ALIAS_DOC_BYTES, MAX_ALIAS_REFS, MAX_FLOW_DEPTH};
#[cfg(test)]
use interpolation::value_needs_interp;

pub(in super::super) fn deserialize_with_merge(content: &str) -> Result<ComposeFile> {
	deserialize_with_merge_interp(content, None)
}

/// The list keys each service and job declared, read from the raw document
/// before it is typed.
///
/// A typed `Vec` cannot tell `cap_drop: []` from an absent `cap_drop`: both
/// are an empty list. The hardened profile needs the difference, because an
/// explicit empty list is a value the operator wrote and it wins over the
/// profile's own. Recorded here, where the document is still a `Value`, and
/// carried on the service through the merges that follow.
pub(in super::super) fn declared_list_keys(
	raw: &serde_yaml::Value,
) -> std::collections::HashMap<String, std::collections::HashSet<String>> {
	/// The keys whose presence the profile needs to tell apart.
	const KEYS: [&str; 3] = ["cap_drop", "security_opt", "tmpfs"];
	let mut out: std::collections::HashMap<String, std::collections::HashSet<String>> =
		std::collections::HashMap::new();
	for section in ["services", "jobs"] {
		let Some(entries) = raw.get(section).and_then(serde_yaml::Value::as_mapping) else {
			continue;
		};
		for (name, entry) in entries {
			let (Some(name), Some(entry)) = (name.as_str(), entry.as_mapping()) else {
				continue;
			};
			let declared: std::collections::HashSet<String> = KEYS
				.iter()
				.filter(|key| entry.contains_key(**key))
				.map(|key| (*key).to_string())
				.collect();
			if !declared.is_empty() {
				out.entry(name.to_string()).or_default().extend(declared);
			}
		}
	}
	out
}

/// A null declaration read from the raw document: the section its service or
/// job is in, its name, and the index of the init step it is in when it is one
/// (`None` for the service or job itself).
struct NullDeclaration {
	section: &'static str,
	name: String,
	step: Option<usize>,
}

/// The null declarations of the raw document. The typed field cannot tell an
/// absent key from a key whose value is null, and a null declaration is still a
/// declaration: it asks for a filter whose policy podup cannot read, so it must
/// be refused rather than read as "no filter".
///
/// Any tag over a null is a declaration, except `!reset`: that is the operator
/// asking for the key to be removed.
fn null_ingress_declarations(raw: &serde_yaml::Value) -> Vec<NullDeclaration> {
	fn is_null(fields: &serde_yaml::Mapping) -> bool {
		match fields.get("x-podup-ingress") {
			Some(serde_yaml::Value::Null) => true,
			Some(serde_yaml::Value::Tagged(tagged)) => {
				tagged.tag != "!reset" && tagged.value.is_null()
			}
			_ => false,
		}
	}
	let mut out = Vec::new();
	for section in ["services", "jobs"] {
		let Some(entries) = raw.get(section).and_then(serde_yaml::Value::as_mapping) else {
			continue;
		};
		for (name, entry) in entries {
			let (Some(name), Some(fields)) = (name.as_str(), entry.as_mapping()) else {
				continue;
			};
			if is_null(fields) {
				out.push(NullDeclaration {
					section,
					name: name.to_string(),
					step: None,
				});
			}
			let steps = fields
				.get("pre_start")
				.and_then(serde_yaml::Value::as_sequence)
				.into_iter()
				.flatten();
			for (index, step) in steps.enumerate() {
				if step.as_mapping().is_some_and(is_null) {
					out.push(NullDeclaration {
						section,
						name: name.to_string(),
						step: Some(index),
					});
				}
			}
		}
	}
	out
}

/// Parse `content` into a [`ComposeFile`], optionally interpolating `${VAR}`
/// references at the scalar level once the YAML document has been parsed.
///
/// Interpolating *after* parsing (rather than on the raw text) is deliberate:
/// the resolved value of a variable is stored verbatim into the existing scalar
/// node, so an env value containing newlines or YAML syntax is treated as data,
/// never as document structure (no key/`privileged: true` injection), an
/// unset/empty variable always yields an in-place empty string (it cannot drop a
/// key or trigger a "mapping values are not allowed" parse error), and multiline
/// or backslash-bearing values are not re-interpreted by the YAML parser.
pub(in super::super) fn deserialize_with_merge_interp(
	content: &str,
	vars: Option<&HashMap<String, String>>,
) -> Result<ComposeFile> {
	let mut value = interpolated_value(content, vars)?;
	super::leading_zero::refuse_leading_zeros(content, &value)?;
	let refresh_clears = super::super::tags::refresh_clears(&value);
	let command_clears = super::super::tags::key_clears(&value, "command");
	let entrypoint_clears = super::super::tags::key_clears(&value, "entrypoint");
	// Drop the merge tags before typing: whether serde tolerates one depends on
	// the field's Rust type, so leaving them in makes `!reset` fail the file on
	// `dns` and do nothing on `ports`. What each tag means is decided by the
	// merge (see `compose::tags`), not by which type happens to be behind a key.
	let directives = super::super::tags::collect(&value);
	let umask_resets = super::super::tags::umask_resets(&value);
	super::super::tags::drop_entry_resets(&mut value);
	super::super::nested_resets::drop_nested_resets(&mut value);
	// Read after the removals above, so every declaration recorded belongs to an
	// entry the typed model will hold, and before the tags are stripped, so a
	// `!reset` on the key is still a tag here.
	let null_ingress = null_ingress_declarations(&value);
	super::super::tags::strip(&mut value);
	super::super::types::service::umask::apply_resets(&mut value, &umask_resets);
	super::super::types::service::umask::validate(&value)?;
	super::textual::stringify_text_fields(&mut value);
	super::scalars::coerce_quoted_scalars(&mut value);
	// The presence of the list keys, read from the raw document: `jobs:` is
	// still in it here, and the typed model cannot carry the difference
	// between an absent key and an explicit empty list.
	let declared_keys = declared_list_keys(&value);
	// Jobs are typed first and on their own, so a bad job is reported by name
	// instead of as a file that failed to parse.
	let jobs = super::super::jobs::extract_jobs(&mut value, content)?;
	crate::compose::types::inputs::mode::check_modes(&value)?;
	// The document is read by reference, so a refused `x-podup-ingress:` value
	// can still be named by service and key from it.
	let mut file: ComposeFile = match <ComposeFile as serde::Deserialize>::deserialize(&value) {
		Ok(file) => file,
		Err(error) => {
			return Err(match super::super::diagnostics::ingress_refusal(&value) {
				Some(message) => crate::error::ComposeError::Invalid(message),
				None => error.into(),
			});
		}
	};
	file.jobs = jobs;
	for (name, service) in &mut file.services {
		if let Some(keys) = declared_keys.get(name) {
			service.declared_keys = keys.clone();
		}
	}
	for (name, job) in &mut file.jobs {
		if let Some(keys) = declared_keys.get(name) {
			job.service.declared_keys = keys.clone();
		}
	}
	// Each recorded declaration is placed on the typed element it was read from,
	// by section and name, and a declaration that finds no element refuses the
	// file rather than being dropped.
	for declaration in null_ingress {
		let service = match declaration.section {
			"services" => file.services.get_mut(&declaration.name),
			_ => file
				.jobs
				.get_mut(&declaration.name)
				.map(|job| &mut job.service),
		};
		let Some(service) = service else {
			return Err(crate::compose::ingress::validate::null_declaration(
				&declaration.name,
			));
		};
		match declaration.step {
			None => service.ingress_declared = true,
			Some(index) => {
				let Some(step) = service.pre_start.get_mut(index) else {
					return Err(crate::compose::ingress::validate::null_declaration(
						&declaration.name,
					));
				};
				step.ingress_declared = true;
			}
		}
	}
	for (name, service) in &mut file.services {
		service.umask_merge_tag = directives
			.get(name)
			.and_then(|keys| keys.get("umask"))
			.copied();
		service.merge_tags = super::super::tags::service_tags(&directives, name);
	}
	for (name, job) in &mut file.jobs {
		job.service.umask_merge_tag = directives
			.get(name)
			.and_then(|keys| keys.get("umask"))
			.copied();
		job.service.merge_tags = super::super::tags::service_tags(&directives, name);
	}
	for (names, entrypoint) in [(command_clears, false), (entrypoint_clears, true)] {
		for name in names {
			let service = match file.services.get_mut(&name) {
				Some(s) => Some(s),
				None => file.jobs.get_mut(&name).map(|j| &mut j.service),
			};
			if let Some(service) = service {
				if entrypoint {
					service.entrypoint = None;
					service.entrypoint_reset = true;
				} else {
					service.command = None;
					service.command_reset = true;
				}
			}
		}
	}
	for name in refresh_clears {
		if let Some(service) = file.services.get_mut(&name) {
			service.pull_refresh_after = None;
			service.pull_refresh_after_reset = true;
		} else if let Some(job) = file.jobs.get_mut(&name) {
			job.service.pull_refresh_after = None;
			job.service.pull_refresh_after_reset = true;
		}
	}
	Ok(file)
}

/// Produce the interpolated, merge-key-resolved YAML `Value` for `content`, the
/// exact transformation [`deserialize_with_merge_interp`] applies before it
/// deserializes into a [`ComposeFile`], stopping one step short.
///
/// The raw nested-key diagnostic needs this post-interpolation document shape:
/// the typed `ComposeFile` has already dropped unknown keys nested inside option
/// blocks, so the diagnostic must diff against the raw document the parser saw.
pub(in super::super) fn interpolated_value(
	content: &str,
	vars: Option<&HashMap<String, String>>,
) -> Result<serde_yaml::Value> {
	guard_flow_depth(content)?;
	guard_alias_expansion(content)?;
	let mut value: serde_yaml::Value = serde_yaml::from_str(content).map_err(|error| {
		super::super::types::service::umask::number_error(content).unwrap_or(error.into())
	})?;
	// After the parse, so a syntax error is still reported as one.
	guard_line_breaks(content)?;
	// Merge keys first: a service built from `<<: *base` has its keys only after
	// they are resolved, and the typing of an interpolated value depends on the
	// key being a direct key of the service.
	// The mode of a secret, a config or a tmpfs goes back to the text it was
	// written as: the reading above made a number of `0o644` that cannot be told
	// from a `420`.
	let _restored = super::mode_text::restore(&mut value, content)?;
	apply_merge_keys(&mut value)?;
	if let Some(vars) = vars {
		// One budget for the whole project. The per-scalar cap cannot see
		// repetition spread across scalars, which is the shape that reached
		// 5.27 GB with no single substitution over 1 MiB, and a per-file
		// budget cannot see it spread across files: 40 included files of
		// 14 MiB held 4 GB. Inside a project scope the files draw on one
		// total; outside one, as for `parse_str`, the file stands alone.
		let mut spent = crate::substitute::project_budget::spent();
		// One dedup set for the whole pass: three references to `${X}` in
		// the same document share one warning, not three.
		let mut warned = HashSet::new();
		interpolate_value(&mut value, vars, &mut spent, &mut warned)?;
		crate::substitute::project_budget::record(spent);
	}
	Ok(value)
}

#[cfg(test)]
#[path = "merge_tests.rs"]
mod tests;
