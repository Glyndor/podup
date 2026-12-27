//! The value libpod receives for a `--since` or `--until` the user typed.

use super::listing::ps::now_unix;

/// The `until` value to send to libpod for `value`.
///
/// A relative duration written without a sign (`10m`, `1h30m`) counts back
/// from now, so it is sent as the Unix time that far before now. libpod adds a
/// positive `until` duration to the current time, so sending the duration as
/// it is would bound the stream that far in the future, not ten minutes ago as
/// Docker Compose reads it. The seconds are rounded down, so a fraction of a
/// second (`500ms`) sends the current time: the bound leaves out nothing that
/// was asked for, and a line inside the last fraction of a second is kept.
/// Every other value goes out as typed: a timestamp, a Unix time (a bare number
/// is one), a negative duration, which libpod already reads as a time before
/// now, and anything that is not a duration. A duration too long to count in
/// seconds reaches back past every line, so it goes out as the Unix epoch.
pub(crate) fn absolute_bound(value: &str) -> String {
	bound_at(value, false)
}

/// The `since` value to send to libpod for `value`, as [`absolute_bound`] does
/// for `until`, except that the seconds are rounded up. A fraction of a second
/// (`500ms`) reaches back a whole second, so no line inside the asked window is
/// lost.
pub(crate) fn absolute_since(value: &str) -> String {
	bound_at(value, true)
}

/// The Unix time `value` names, counted back from now, with the seconds of a
/// relative duration rounded up when `round_up` is set and down otherwise.
fn bound_at(value: &str, round_up: bool) -> String {
	let text = value.trim();
	// Every duration unit ends in `s`, `m` or `h`. A bare number, a timestamp
	// and the forms the duration parser would read a number out of all end in
	// something else and are sent as typed.
	let is_relative = text.ends_with(['s', 'm', 'h']);
	let whole = if round_up {
		crate::size::parse_duration_secs_rounded_up(text)
	} else {
		crate::size::parse_duration_secs(text)
	};
	let secs = whole.and_then(|secs| i64::try_from(secs).ok());
	match (is_relative, secs) {
		// A duration that reaches back before the epoch goes out as the epoch, the
		// same as one too long to count in seconds: no negative time is sent.
		(true, Some(secs)) => now_unix().saturating_sub(secs).max(0).to_string(),
		(true, None) if is_duration_shaped(text) => "0".to_string(),
		_ => value.to_string(),
	}
}

/// Whether `text` is number-and-unit pairs in units the duration parser knows,
/// where a bare number counts seconds. Text of any other shape is not a duration.
fn is_duration_shaped(text: &str) -> bool {
	let mut rest = text;
	let mut pairs = 0usize;
	while !rest.is_empty() {
		let number_end = rest
			.find(|c: char| !(c.is_ascii_digit() || c == '.'))
			.unwrap_or(rest.len());
		let (number, after) = rest.split_at(number_end);
		if !number.starts_with(|c: char| c.is_ascii_digit()) || number.matches('.').count() > 1 {
			return false;
		}
		let unit_end = after
			.find(|c: char| c.is_ascii_digit() || c == '.')
			.unwrap_or(after.len());
		let (unit, next) = after.split_at(unit_end);
		if !matches!(unit, "" | "ns" | "us" | "µs" | "ms" | "s" | "m" | "h") {
			return false;
		}
		rest = next;
		pairs += 1;
	}
	pairs > 0
}

#[cfg(test)]
#[path = "bound_tests.rs"]
mod tests;
