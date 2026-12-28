//! The policy against a checked head: hosts, rules, upgrades, the declared body size, in this order.

use std::cell::Cell;
use std::collections::BTreeMap;

use podup_wire::host::Host;

use super::head::{host_of, same_method, Body, Head};
use super::path::{
	name, trimmed_segment, Judged, Reading, MAX_WORK, WORK_PER_HEAD_BYTE, WORK_WITHOUT_HEAD_LIMIT,
};
use crate::header::header_key;
use crate::policy::{Clause, Deny, PathTest, Policy, Script, Unlisted, Upgrade};
use crate::Refusal;

/// What a request that passed is sent on with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verdict {
	/// The value of the `Host` header for the upstream; none when the client sent none and hosts pass.
	pub host: Option<String>,
	/// The upgrade protocols let through.
	pub upgrade: Vec<String>,
}

/// Judges a head.
///
/// # Errors
///
/// The first step that refuses.
pub fn judge(policy: &Policy, head: &Head) -> Result<Verdict, Refusal> {
	judge_counting(policy, head, &Cell::new(0))
}

/// `judge`, counting in `lowered` the lowercase conversions of the readings it makes.
pub(crate) fn judge_counting(
	policy: &Policy,
	head: &Head,
	lowered: &Cell<usize>,
) -> Result<Verdict, Refusal> {
	let host = host(policy, head)?;
	// The readings of the path are built once, after the host is checked: a request for a host that is not listed never
	// pays for them.
	let judged = head.target.judged_with(work_budget(policy))?;
	lowered.set(lowered.get() + judged.lowered);
	let readings = &judged.readings;
	if let Some(rule) = policy
		.denies
		.iter()
		.find(|rule| denies(rule, head, &judged))
	{
		return Err(Refusal::new(&rule.id, 403));
	}
	let methods = policy
		.methods
		.iter()
		.filter(|rule| !rule.methods.contains(&head.method))
		.map(|rule| &rule.id);
	let scripts = policy
		.scripts
		.iter()
		.filter(|rule| !script_allows(rule, head, readings))
		.map(|rule| &rule.id);
	if let Some(id) = methods.chain(scripts).min() {
		return Err(Refusal::new(id, 403));
	}
	let upgrade = upgrades(policy, head, readings);
	if !head.upgrade.is_empty() && upgrade.is_empty() {
		return Err(Refusal::new("upgrade.refused", 403));
	}
	if let (Some(max), Body::Length(length)) = (policy.limits.body_bytes, head.body) {
		if length > max {
			return Err(Refusal::new("limit.body", 413));
		}
	}
	Ok(Verdict { host, upgrade })
}

/// A host as it is written in a `Host` header.
pub(crate) fn written(host: &Host) -> String {
	match host {
		Host::Name(name) => name.clone(),
		Host::Address(address) if address.is_ipv6() => format!("[{address}]"),
		Host::Address(address) => address.to_string(),
	}
}

fn host(policy: &Policy, head: &Head) -> Result<Option<String>, Refusal> {
	match policy.unlisted {
		Unlisted::Pass => Ok(head
			.host
			.as_deref()
			.and_then(host_of)
			.map(|host| written(&host))),
		Unlisted::Status(status) => head
			.host
			.as_deref()
			.and_then(host_of)
			.filter(|host| policy.hosts.contains(host))
			.map(|host| Some(written(&host)))
			.ok_or_else(|| Refusal::new("host.unlisted", status)),
	}
}

fn denies(rule: &Deny, head: &Head, judged: &Judged) -> bool {
	rule.clauses
		.iter()
		.all(|clause| matches(clause, head, judged))
}

fn matches(clause: &Clause, head: &Head, judged: &Judged) -> bool {
	match clause {
		Clause::Header { name, value } => {
			let key = header_key(name);
			head.fields.iter().any(|(field, sent)| {
				header_key(field) == key
					&& value
						.as_ref()
						.is_none_or(|v| sent.trim_ascii().eq_ignore_ascii_case(v.as_bytes()))
			})
		}
		Clause::Method(methods) => methods.iter().any(|name| same_method(&head.method, name)),
		// A deny rule matches when any reading of the path matches; see `path::closure` for the readings.
		// The readings and the values are both in lower case already: see `Judged::views` and `clause::parse`.
		Clause::Path(test, values) => judged
			.views
			.iter()
			.any(|view| values.iter().any(|value| path_matches(*test, view, value))),
		Clause::Form(form) => judged.forms.contains(*form),
		Clause::Chunked => head.body == Body::Chunked,
		Clause::RepeatedQuery => head.target.repeated_query(),
		Clause::Upgrade => !head.upgrade.is_empty(),
	}
}

/// One trailing `/` does not count, except when it is the whole path.
fn trimmed(path: &[u8]) -> &[u8] {
	match path.strip_suffix(b"/") {
		Some(rest) if !rest.is_empty() => rest,
		_ => path,
	}
}

fn path_matches(test: PathTest, view: &[u8], value: &str) -> bool {
	let value = value.as_bytes();
	let mut segments = view.split(|b| *b == b'/').filter(|s| !s.is_empty());
	match test {
		PathTest::Path => trimmed(view) == trimmed(value),
		PathTest::Prefix => view.starts_with(value),
		PathTest::Suffix => trimmed(view).ends_with(trimmed(value)),
		PathTest::Segment => segments.any(|s| s == value),
		PathTest::SegmentPrefix => segments.any(|s| s.starts_with(value)),
		PathTest::SegmentSuffix => segments.any(|s| s.ends_with(value)),
		PathTest::SegmentContains => segments.any(|s| contains(s, value)),
		PathTest::Last => segments.next_back() == Some(value),
	}
}

/// Whether `needle` occurs in `haystack`. A value is never empty (the parser refuses it), so the empty needle, which
/// `windows` cannot take, matches nothing.
fn contains(haystack: &[u8], needle: &[u8]) -> bool {
	!needle.is_empty()
		&& haystack
			.windows(needle.len())
			.any(|window| window == needle)
}

/// A path that names a script passes only when the path agrees with itself and is one of the listed paths. A segment
/// names a script when it ends with one of the rule's suffixes, either as it is written or after its `;` parameters are
/// cut off, as a server that cuts them reads it, so a `;` cannot hide the suffix.
fn script_allows(rule: &Script, head: &Head, readings: &[Reading]) -> bool {
	let ends_with_suffix = |segment: &[u8]| {
		let segment = trimmed_segment(segment).to_ascii_lowercase();
		rule.suffixes
			.iter()
			.any(|suffix| segment.ends_with(suffix.as_bytes()))
	};
	let is_script = readings.iter().any(|reading| {
		reading
			.bytes
			.split(|b| *b == b'/' || *b == b'\\')
			.any(|segment| ends_with_suffix(segment) || ends_with_suffix(name(segment)))
	});
	!is_script
		|| head
			.target
			.agreed()
			.is_some_and(|path| rule.paths.iter().any(|p| p.as_bytes() == path))
}

/// Whether `path` is `prefix` or lies under it: a prefix that ends in `/` covers everything below it, any other prefix
/// covers a path only when the next byte is `/`, so `/ws` lists `/ws` and `/ws/x` and not `/wsfoo`.
fn under(path: &[u8], prefix: &[u8]) -> bool {
	path == prefix
		|| (path.starts_with(prefix)
			&& (prefix.ends_with(b"/") || path.get(prefix.len()) == Some(&b'/')))
}

/// The protocols of the request that some `upgrade allow` line lets through at this path. An upgrade is granted only when
/// no reading of the path climbed above the root, with a prefix listed or not. With a prefix listed, every reading must
/// also be under it, on a segment boundary, and the path must agree with itself (`agreed`).
/// Whether the line names the protocol: a line with no list names every protocol but `h2c`.
fn names(line: &Upgrade, protocol: &str) -> bool {
	match &line.protocols {
		Some(list) => list.iter().any(|named| named == protocol),
		None => protocol != "h2c",
	}
}

/// Whether a line lets the upgrade through at this path, the protocol already named and no reading climbed. With no prefix
/// that is so; otherwise every reading is under one of the prefixes and the path agrees with itself and is under one. `rows`
/// holds, for each prefix, which readings lie under it: a row is built once per prefix, the first time a line needs it.
fn grants<'p>(
	line: &'p Upgrade,
	readings: &[Reading],
	agreed: Option<&[u8]>,
	rows: &mut BTreeMap<&'p str, Vec<bool>>,
) -> bool {
	if line.prefixes.is_empty() {
		return true;
	}
	for prefix in &line.prefixes {
		rows.entry(prefix.as_str()).or_insert_with(|| {
			readings
				.iter()
				.map(|reading| under(&reading.bytes, prefix.as_bytes()))
				.collect()
		});
	}
	let every_reading = (0..readings.len()).all(|index| {
		line.prefixes
			.iter()
			.any(|prefix| rows.get(prefix.as_str()).and_then(|row| row.get(index)) == Some(&true))
	});
	every_reading
		&& agreed.is_some_and(|path| {
			line.prefixes
				.iter()
				.any(|prefix| under(path, prefix.as_bytes()))
		})
}

/// The protocols of the request that some `upgrade allow` line lets through at this path, in the order the request names
/// them. The path facts are asked once: `agreed` is called at most once, and not at all when the request names no protocol
/// or a reading climbed. A line
/// is tested for a protocol by name first, so a line that names none of the request's protocols costs nothing.
fn upgrades_with<'a>(
	policy: &Policy,
	head: &'a Head,
	readings: &[Reading],
	agreed: impl Fn() -> Option<&'a [u8]>,
) -> Vec<String> {
	if head.upgrade.is_empty() || readings.iter().any(|reading| reading.climbed) {
		return Vec::new();
	}
	let agreed = agreed();
	let mut rows = BTreeMap::new();
	let mut here: Vec<Option<bool>> = vec![None; policy.upgrades.len()];
	let mut granted = Vec::new();
	for protocol in &head.upgrade {
		let mut allowed = false;
		for (index, line) in policy.upgrades.iter().enumerate() {
			if !names(line, protocol) {
				continue;
			}
			let ok = match here[index] {
				Some(ok) => ok,
				None => {
					let ok = grants(line, readings, agreed, &mut rows);
					here[index] = Some(ok);
					ok
				}
			};
			if ok {
				allowed = true;
				break;
			}
		}
		if allowed {
			granted.push(protocol.clone());
		}
	}
	granted
}

/// The protocols of the request that some `upgrade allow` line lets through at this path.
fn upgrades(policy: &Policy, head: &Head, readings: &[Reading]) -> Vec<String> {
	upgrades_with(policy, head, readings, || head.target.agreed())
}

/// The most bytes the closure of a path may copy: the effective head limit times `WORK_PER_HEAD_BYTE`, never under the
/// floor `MAX_WORK`. The effective head limit is `HEAD_CAP` when the policy turns the limit off, so that case is
/// `WORK_WITHOUT_HEAD_LIMIT`, which is `HEAD_CAP * WORK_PER_HEAD_BYTE`; the largest value of the limit gives the same.
fn work_budget(policy: &Policy) -> usize {
	match policy.limits.head_bytes {
		Some(head) => MAX_WORK.max(head.saturating_mul(WORK_PER_HEAD_BYTE)),
		None => WORK_WITHOUT_HEAD_LIMIT,
	}
}

#[cfg(test)]
#[path = "judge_tests.rs"]
mod tests;
