//! The rule lines of a policy, and the three lines podup writes.

use std::collections::BTreeSet;

use podup_wire::host::{normalise_host, parse_port};

use super::clause::{self, is_set_name, is_token, is_value, PER_LINE_VALUES};
use super::{AllowMethod, At, Deny, Draft, PolicyError, Script, Strip};

/// Prefixes that name what the program itself refuses or does; no rule may use one.
const RESERVED: [&str; 6] = ["core.", "limit.", "host.", "upgrade.", "log.", "upstream."];
/// Headers a `strip` line may not name: the program needs them to frame the request.
const KEPT: [&str; 4] = ["host", "content-length", "transfer-encoding", "connection"];
/// The most values one line carries, and the most one set holds.
const PER_LINE: usize = 32;
const PER_SET: usize = 64;

/// Applies one rule line or generated line to the draft. `Ok(false)` when the first word is neither.
pub(super) fn apply(draft: &mut Draft, at: &At, words: &[&str]) -> Result<bool, PolicyError> {
	match words.first().copied().unwrap_or_default() {
		"deny" => deny(draft, at, words),
		"strip" => strip(draft, at, words),
		"allow-method" => allow_method(draft, at, words),
		"script" => script(draft, at, words),
		"set" => set(draft, at, words),
		"except" => except(draft, at, words),
		"listen" => listen(draft, at, words),
		"upstream" => upstream(draft, at, words),
		"identity" => identity(draft, at, words),
		_ => return Ok(false),
	}?;
	Ok(true)
}

fn count(at: &At, words: &[&str], from: usize, to: usize) -> Result<(), PolicyError> {
	if (from..=to).contains(&words.len()) {
		Ok(())
	} else {
		Err(at.error("wrong number of words"))
	}
}

/// Whether the word has the shape of a rule id.
fn id_shape(word: &str) -> bool {
	let plain = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
	word.len() <= 64
		&& word.bytes().next().is_some_and(plain)
		&& word.bytes().all(|b| plain(b) || b == b'.' || b == b'-')
}

fn reserved(id: &str) -> bool {
	RESERVED.iter().any(|prefix| id.starts_with(prefix))
}

/// The id of a rule being declared.
fn new_id(at: &At, word: &str) -> Result<String, PolicyError> {
	if !id_shape(word) {
		return Err(at.error("not a valid rule id"));
	}
	if reserved(word) {
		return Err(at.error("this id prefix is reserved"));
	}
	Ok(word.to_string())
}

fn deny(draft: &mut Draft, at: &At, words: &[&str]) -> Result<(), PolicyError> {
	count(at, words, 2, 10)?;
	if words.len() == 2 {
		return Err(at.error("deny needs at least one clause"));
	}
	let id = new_id(at, words[1])?;
	let clauses = words[2..]
		.iter()
		.map(|word| clause::parse(word).map_err(|reason| at.error(reason)))
		.collect::<Result<Vec<_>, _>>()?;
	draft.denies.push((at.clone(), Deny { id, clauses }));
	Ok(())
}

fn strip(draft: &mut Draft, at: &At, words: &[&str]) -> Result<(), PolicyError> {
	count(at, words, 3, 18)?;
	let id = new_id(at, words[1])?;
	let mut headers = Vec::new();
	for word in &words[2..] {
		if !is_token(word) {
			return Err(at.error("not a header name"));
		}
		let name = word.to_ascii_lowercase();
		if KEPT.contains(&name.as_str()) {
			return Err(at.error("this header cannot be stripped"));
		}
		headers.push(name);
	}
	draft.strips.push((at.clone(), Strip { id, headers }));
	Ok(())
}

fn allow_method(draft: &mut Draft, at: &At, words: &[&str]) -> Result<(), PolicyError> {
	count(at, words, 3, 3)?;
	let id = new_id(at, words[1])?;
	if words[2].split(',').count() > PER_LINE_VALUES {
		return Err(at.error("too many values on one line"));
	}
	if !words[2].split(',').all(is_token) {
		return Err(at.error("not a method"));
	}
	let methods = words[2].split(',').map(str::to_string).collect();
	draft
		.methods
		.push((at.clone(), AllowMethod { id, methods }));
	Ok(())
}

fn script(draft: &mut Draft, at: &At, words: &[&str]) -> Result<(), PolicyError> {
	count(at, words, 4, 3 + PER_LINE)?;
	let id = new_id(at, words[1])?;
	if words[2].split(',').count() > PER_LINE_VALUES {
		return Err(at.error("too many values on one line"));
	}
	let mut suffixes = Vec::new();
	for suffix in words[2].split(',') {
		if suffix.len() < 2 || !suffix.starts_with('.') {
			return Err(at.error("a script suffix starts with a dot"));
		}
		if !is_value(suffix) {
			return Err(at.error("not a valid value"));
		}
		suffixes.push(suffix.to_ascii_lowercase());
	}
	let mut paths = Vec::new();
	for path in &words[3..] {
		if !is_value(path) {
			return Err(at.error("not a valid value"));
		}
		match path.strip_prefix('@') {
			Some(name) if !is_set_name(name) => return Err(at.error("not a valid set name")),
			None if !path.starts_with('/') => return Err(at.error("a script path starts with /")),
			_ => paths.push((*path).to_string()),
		}
	}
	draft.scripts.push((
		at.clone(),
		Script {
			id,
			suffixes,
			paths,
		},
	));
	Ok(())
}

fn set(draft: &mut Draft, at: &At, words: &[&str]) -> Result<(), PolicyError> {
	if words.len() < 3 {
		return Err(at.error("set needs a name and at least one value"));
	}
	count(at, words, 3, 2 + PER_LINE)?;
	if !is_set_name(words[1]) {
		return Err(at.error("not a valid set name"));
	}
	let sets = if draft.from_user {
		&mut draft.user_sets
	} else {
		&mut draft.sets
	};
	let values: &mut BTreeSet<String> = sets.entry(words[1].to_string()).or_default();
	for value in &words[2..] {
		if !is_value(value) {
			return Err(at.error("not a valid value"));
		}
		values.insert((*value).to_string());
	}
	if values.len() > PER_SET {
		return Err(at.error("too many values for one set"));
	}
	Ok(())
}

fn except(draft: &mut Draft, at: &At, words: &[&str]) -> Result<(), PolicyError> {
	if words.len() < 3 {
		return Err(at.error("except needs a reason"));
	}
	let id = words[1];
	if !id_shape(id) {
		return Err(at.error("not a valid rule id"));
	}
	if reserved(id) {
		return Err(at.error(format!("this rule cannot be excepted: {id}")));
	}
	let reason = words[2..].join(" ");
	if reason.len() > 200 {
		return Err(at.error("the reason is too long"));
	}
	draft.excepts.push((at.clone(), id.to_string(), reason));
	Ok(())
}

fn listen(draft: &mut Draft, at: &At, words: &[&str]) -> Result<(), PolicyError> {
	count(at, words, 2, 2)?;
	let port =
		parse_port(words[1]).ok_or_else(|| at.error("a port must be a number from 1 to 65535"))?;
	if draft.listen.replace(port).is_some() {
		return Err(at.error("listen is given twice"));
	}
	Ok(())
}

fn upstream(draft: &mut Draft, at: &At, words: &[&str]) -> Result<(), PolicyError> {
	count(at, words, 3, 3)?;
	let host = normalise_host(words[1])
		.map_err(|_| at.error("the host is not a valid name or address"))?;
	let port =
		parse_port(words[2]).ok_or_else(|| at.error("a port must be a number from 1 to 65535"))?;
	if draft.upstream.replace((host, port)).is_some() {
		return Err(at.error("upstream is given twice"));
	}
	Ok(())
}

fn identity(draft: &mut Draft, at: &At, words: &[&str]) -> Result<(), PolicyError> {
	count(at, words, 2, 2)?;
	if words[1].len() > 200 || !words[1].bytes().all(|b| b.is_ascii_graphic()) {
		return Err(at.error("not a valid identity"));
	}
	if draft.identity.replace(words[1].to_string()).is_some() {
		return Err(at.error("identity is given twice"));
	}
	Ok(())
}

#[cfg(test)]
#[path = "line_tests.rs"]
mod tests;
