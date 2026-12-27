//! Variable names in a value map: an exact match first, and on Windows a match
//! that ignores ASCII case, since the system treats `PATH`, `Path` and `path` as
//! one variable.
//!
//! The map stays a `HashMap<String, String>`. Every place that looks a name up
//! goes through [`get`], and every place that adds one goes through `put`,
//! so a name is never stored twice in two spellings. The name a value is stored
//! under is the spelling of the layer that won, and a name written in a compose
//! file is still the one the container receives.

use std::collections::HashMap;

/// Whether names compare without ASCII case on this host.
pub const IGNORE_CASE: bool = cfg!(windows);

/// The value of `name`. An entry with exactly that name wins. Otherwise, when
/// `ignore_case` is set, the entry whose name equals `name` ignoring ASCII case.
pub fn get<'a>(
	vars: &'a HashMap<String, String>,
	name: &str,
	ignore_case: bool,
) -> Option<&'a String> {
	if let Some(value) = vars.get(name) {
		return Some(value);
	}
	if !ignore_case {
		return None;
	}
	vars.iter()
		.find(|(key, _)| key.eq_ignore_ascii_case(name))
		.map(|(_, value)| value)
}

/// Store `value` under `name`. When `ignore_case` is set, an entry whose name
/// differs only in ASCII case is replaced, so the map keeps one entry per name
/// and the spelling stored is the one given here.
pub(crate) fn put(
	vars: &mut HashMap<String, String>,
	name: &str,
	value: String,
	ignore_case: bool,
) {
	if ignore_case {
		vars.retain(|key, _| key == name || !key.eq_ignore_ascii_case(name));
	}
	vars.insert(name.to_string(), value);
}

#[cfg(test)]
#[path = "names_tests.rs"]
mod tests;
