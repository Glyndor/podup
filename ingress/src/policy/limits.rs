//! The limits of a policy: each has a starting value and can be switched off with `off`. A head limit that is switched
//! off leaves the server its hard cap on the head: a request head is never read past 1 MiB, nor a response head.

use std::collections::BTreeMap;
use std::time::Duration;

/// How many requests in how long, and how many of them may arrive at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rate {
	/// Requests per period.
	pub count: u32,
	/// The period in seconds: 1, 60 or 3600.
	pub per_secs: u32,
	/// How many may arrive together.
	pub burst: u32,
	/// The time between two requests, in microseconds, rounded up.
	pub interval_us: u64,
}

/// Every limit; `None` is switched off.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Limits {
	/// The most bytes of a request head.
	pub head_bytes: Option<usize>,
	/// The most header lines of a request.
	pub headers: Option<usize>,
	/// The most bytes of a request body.
	pub body_bytes: Option<u64>,
	/// The most bytes of a response head.
	pub response_head_bytes: Option<usize>,
	/// Connecting to the upstream.
	pub connect: Option<Duration>,
	/// Reading a request head.
	pub head: Option<Duration>,
	/// Silence in a request body.
	pub body_idle: Option<Duration>,
	/// Receiving a request: its head, the `100 Continue` and its body, from the first byte to the last. The wait for the
	/// response and the relay of the response are not in it.
	pub request: Option<Duration>,
	/// The whole response, from its first byte to its last byte relayed. An upgraded connection is not in it.
	pub response: Option<Duration>,
	/// The wait for the upstream's response once the request has been sent: from the last byte of its head and body
	/// (from the last byte of its head when there is no body) until the first byte of the response head. An upstream
	/// that answers before the body is finished is relayed, and the rest of the body is not sent. The upload itself is
	/// bounded by `request-secs` and `body-idle-secs`, not by this limit.
	pub upstream: Option<Duration>,
	/// Silence in a response.
	pub response_idle: Option<Duration>,
	/// Silence on an upgraded connection.
	pub upgrade_idle: Option<Duration>,
	/// The life of an upgraded connection.
	pub upgrade_max: Option<Duration>,
	/// The most bytes a client may send ahead of the answer to its upgrade.
	pub upgrade_hold_bytes: usize,
	/// Connections served at once.
	pub connections: Option<usize>,
	/// The rate of all requests, charged once per request after its head is read. A connection refused for want of a
	/// seat spends no token.
	pub rate: Option<Rate>,
	/// Connections of one client at once.
	pub client_connections: Option<usize>,
	/// The rate of one client, charged once per request after its head is read. A connection refused for want of a
	/// seat of that client spends no token.
	pub client_rate: Option<Rate>,
	/// Entries of the client table.
	pub client_table: usize,
	/// How many bits of an IPv6 address name one client.
	pub client_v6_prefix: u8,
}

/// Name, smallest value, largest value, whether `off` is allowed.
const TABLE: [(&str, u64, u64, bool); 22] = [
	("head-bytes", 1024, 1_048_576, true),
	("headers", 1, 1024, true),
	("body-bytes", 1, 1_099_511_627_776, true),
	("response-head-bytes", 1024, 1_048_576, true),
	("connect-secs", 1, 300, true),
	("head-secs", 1, 300, true),
	("body-idle-secs", 1, 3600, true),
	("request-secs", 1, 86_400, true),
	("response-secs", 1, 86_400, true),
	("upstream-secs", 1, 3600, true),
	("response-idle-secs", 1, 86_400, true),
	("upgrade-idle-secs", 1, 86_400, true),
	("upgrade-max-secs", 1, 604_800, true),
	("upgrade-hold-bytes", 0, 65_536, false),
	("connections", 1, 65_535, true),
	("rate", 1, 100_000, true),
	("burst", 1, 100_000, false),
	("client-connections", 1, 65_535, true),
	("client-rate", 1, 100_000, true),
	("client-burst", 1, 100_000, false),
	("client-table", 16, 1_048_576, false),
	("client-v6-prefix", 1, 128, false),
];

/// A value as written.
#[derive(Debug, Clone, Copy)]
enum Value {
	Off,
	Number(u64),
	Rate(u32, u32),
}

/// The `limit` lines seen so far.
#[derive(Debug, Default)]
pub(super) struct Given {
	values: BTreeMap<&'static str, Value>,
}

impl Given {
	/// Takes one `limit NAME VALUE` line.
	pub(super) fn set(&mut self, name: &str, value: &str) -> Result<(), String> {
		let Some(&(name, min, max, off)) = TABLE.iter().find(|row| row.0 == name) else {
			return Err("unknown limit".to_string());
		};
		if self.values.contains_key(name) {
			return Err(format!("limit {name} is given twice"));
		}
		let range = || {
			let tail = if off { " or off" } else { "" };
			format!("limit {name} must be from {min} to {max}{tail}")
		};
		let read = if value == "off" {
			if !off {
				return Err(range());
			}
			Value::Off
		} else if name == "rate" || name == "client-rate" {
			let (count, per) = match value.split_once('/') {
				None => (value, 1),
				Some((count, "m")) => (count, 60),
				Some((count, "h")) => (count, 3600),
				Some(_) => return Err(range()),
			};
			let count = number(count, min, max).ok_or_else(range)?;
			Value::Rate(u32::try_from(count).map_err(|_| range())?, per)
		} else {
			Value::Number(number(value, min, max).ok_or_else(range)?)
		};
		self.values.insert(name, read);
		Ok(())
	}

	/// The limits with the starting values filled in.
	pub(super) fn resolve(&self) -> Result<Limits, &'static str> {
		let size = |name, start| {
			self.number(name, start)
				.and_then(|n| usize::try_from(n).ok())
		};
		let secs = |name, start| self.number(name, Some(start)).map(Duration::from_secs);
		let rate = self.rate("rate", "burst", "limit burst needs limit rate")?;
		let client_rate = self.rate(
			"client-rate",
			"client-burst",
			"limit client-burst needs limit client-rate",
		)?;
		Ok(Limits {
			head_bytes: size("head-bytes", Some(16_384)),
			headers: size("headers", Some(100)),
			body_bytes: self.number("body-bytes", Some(1_048_576)),
			response_head_bytes: size("response-head-bytes", Some(65_536)),
			connect: secs("connect-secs", 10),
			head: secs("head-secs", 10),
			body_idle: secs("body-idle-secs", 30),
			request: secs("request-secs", 300),
			response: secs("response-secs", 3600),
			upstream: secs("upstream-secs", 60),
			response_idle: secs("response-idle-secs", 60),
			upgrade_idle: secs("upgrade-idle-secs", 300),
			upgrade_max: secs("upgrade-max-secs", 3600),
			upgrade_hold_bytes: size("upgrade-hold-bytes", Some(4096)).unwrap_or(4096),
			connections: size("connections", Some(256)),
			rate,
			client_connections: size("client-connections", None),
			client_rate,
			client_table: size("client-table", Some(4096)).unwrap_or(4096),
			client_v6_prefix: self
				.number("client-v6-prefix", Some(64))
				.and_then(|n| u8::try_from(n).ok())
				.unwrap_or(64),
		})
	}

	fn number(&self, name: &str, start: Option<u64>) -> Option<u64> {
		match self.values.get(name) {
			None => start,
			Some(Value::Number(n)) => Some(*n),
			Some(Value::Off | Value::Rate(..)) => None,
		}
	}

	fn rate(
		&self,
		name: &str,
		burst: &str,
		lonely: &'static str,
	) -> Result<Option<Rate>, &'static str> {
		let burst = self.number(burst, None).and_then(|n| u32::try_from(n).ok());
		match self.values.get(name) {
			Some(&Value::Rate(count, per_secs)) => Ok(Some(Rate {
				count,
				per_secs,
				burst: burst.unwrap_or(count),
				interval_us: (u64::from(per_secs) * 1_000_000).div_ceil(u64::from(count.max(1))),
			})),
			_ if burst.is_some() => Err(lonely),
			_ => Ok(None),
		}
	}
}

/// A number written in digits alone, inside the range.
fn number(text: &str, min: u64, max: u64) -> Option<u64> {
	if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
		return None;
	}
	text.parse::<u64>().ok().filter(|n| (min..=max).contains(n))
}

#[cfg(test)]
#[path = "limits_tests.rs"]
mod tests;
