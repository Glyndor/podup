//! The log lines. The body and the query string are never written; the fields that carry what the client sent, the
//! method, the host and the path, are written only when the policy asks for them.

use podup_wire::log::Line;

use crate::policy::{Log, Policy};

/// What is known of a request; an empty value is not known.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Seen {
	/// The client address.
	pub client: String,
	/// The method.
	pub method: String,
	/// The host.
	pub host: String,
	/// The path, without the query.
	pub path: String,
}

/// Adds the fields the policy asks for, and ends the line.
fn finish(mut line: Line, policy: &Policy, seen: &Seen) -> String {
	let asked = policy.log_fields;
	for (wanted, key, value) in [
		(asked.client, "client", &seen.client),
		(asked.method, "method", &seen.method),
		(asked.host, "host", &seen.host),
		(asked.path, "path", &seen.path),
	] {
		if wanted && !value.is_empty() {
			line = line.text(key, value);
		}
	}
	line.finish()
}

/// The line of a refusal.
pub fn refused(now: u64, rule: &str, status: u16, policy: &Policy, seen: &Seen) -> Option<String> {
	(policy.log != Log::Off).then(|| {
		let line = Line::new(now)
			.text("event", "refused")
			.text("rule", rule)
			.number("status", u64::from(status))
			.text("policy", &policy.identity);
		finish(line, policy, seen)
	})
}

/// The line of a request that was sent on, written under `log all`.
pub fn request(now: u64, status: u16, policy: &Policy, seen: &Seen) -> Option<String> {
	(policy.log == Log::All).then(|| {
		let line = Line::new(now)
			.text("event", "request")
			.number("status", u64::from(status))
			.text("policy", &policy.identity);
		finish(line, policy, seen)
	})
}

/// The line written when the filter starts listening.
pub fn listening(now: u64, policy: &Policy) -> Option<String> {
	(policy.log != Log::Off).then(|| {
		Line::new(now)
			.text("event", "listening")
			.number("port", u64::from(policy.listen))
			.text("policy", &policy.identity)
			.finish()
	})
}

/// The line written when the filter stops, with the connections it cut.
pub fn stopped(now: u64, open: u64, policy: &Policy) -> Option<String> {
	(policy.log != Log::Off).then(|| {
		Line::new(now)
			.text("event", "stopped")
			.number("open", open)
			.text("policy", &policy.identity)
			.finish()
	})
}

#[cfg(test)]
#[path = "event_tests.rs"]
mod tests;
