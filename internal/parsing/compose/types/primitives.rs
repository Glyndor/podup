//! Primitive compose field types shared across multiple service keys.
//!
//! [`StringOrList`] is a single string or list of strings (used in `dns:`, `cap_add:`, etc.).
//! [`Labels`] is the list or map form for `labels:`.
//! [`LoggingConfig`] is the `logging:` driver and options.
//! [`Sysctls`] is the list or map form for `sysctls:`.

pub use super::command::Command;
use indexmap::IndexMap;
use serde::de::{MapAccess, SeqAccess};
use serde::{Deserialize, Serialize};

use super::shape::{self, Shape};
use std::collections::HashMap;

/// The two shapes `extra_hosts:` is written in.
enum ExtraHosts {
	List(Vec<String>),
	Map(IndexMap<String, String>),
}

impl<'de> Deserialize<'de> for ExtraHosts {
	fn deserialize<D: serde::Deserializer<'de>>(de: D) -> Result<Self, D::Error> {
		shape::read(de)
	}
}

impl<'de> Shape<'de> for ExtraHosts {
	const REASON: &'static str = shape::EXTRA_HOSTS;

	fn list<A: SeqAccess<'de>>(list: A) -> Result<Self, A::Error> {
		shape::items(list).map(ExtraHosts::List)
	}

	fn mapping<A: MapAccess<'de>>(mapping: A) -> Result<Self, A::Error> {
		shape::entries(mapping).map(ExtraHosts::Map)
	}
}

/// Deserialize `extra_hosts` accepting either the list form (`["host:ip"]`) or
/// the mapping form (`{host: ip}`), normalizing both to `host:ip` strings so
/// the rest of the pipeline sees a single shape. Docker Compose accepts both,
/// and in the list form it takes `host=ip` as well as `host:ip`.
pub(crate) fn deserialize_extra_hosts<'de, D>(de: D) -> Result<Vec<String>, D::Error>
where
	D: serde::Deserializer<'de>,
{
	Ok(match ExtraHosts::deserialize(de)? {
		ExtraHosts::List(v) => v.into_iter().map(|e| normalize_extra_host(&e)).collect(),
		ExtraHosts::Map(m) => m
			.into_iter()
			.map(|(host, ip)| format!("{host}:{ip}"))
			.collect(),
	})
}

/// Rewrite a `host=ip` entry as `host:ip`, the only spelling the engine and the
/// build endpoint read. The first separator decides: a host name holds neither
/// character, so everything after it, including the colons of an IPv6 address,
/// belongs to the address. An entry already in `host:ip` form is returned as is.
fn normalize_extra_host(entry: &str) -> String {
	match entry.find([':', '=']) {
		Some(i) if entry.as_bytes()[i] == b'=' => format!("{}:{}", &entry[..i], &entry[i + 1..]),
		_ => entry.to_string(),
	}
}

/// Deserialize a field that the compose spec allows as either a YAML number or a
/// quoted string, normalizing to `Option<String>`. `cpus: 0.5` (number) and
/// `cpus: "0.5"` (string) both parse; an absent key stays `None`. Used for the
/// `cpus:` limits, which the spec writes unquoted but podup stores as a string.
pub(crate) fn deserialize_opt_string_or_number<'de, D>(de: D) -> Result<Option<String>, D::Error>
where
	D: serde::Deserializer<'de>,
{
	#[derive(Deserialize)]
	#[serde(untagged, expecting = "expected text or a number")]
	enum StringOrNumber {
		Str(String),
		Int(i64),
		// Between the integer and the float arms: a value past `i64::MAX` keeps
		// its digits here, where the float arm would round them.
		UInt(u64),
		Float(f64),
	}
	Ok(Option::<StringOrNumber>::deserialize(de)?.map(|v| match v {
		StringOrNumber::Str(s) => s,
		StringOrNumber::Int(i) => i.to_string(),
		StringOrNumber::UInt(u) => u.to_string(),
		StringOrNumber::Float(fl) => fl.to_string(),
	}))
}

/// A field that accepts either a single string or a list of strings.
#[derive(Debug, Clone, Deserialize, Serialize, Default)]
#[serde(untagged, expecting = "expected text or a list of text")]
pub enum StringOrList {
	/// The field was absent.
	#[default]
	Empty,
	/// A single string value.
	Single(String),
	/// A list of string values.
	List(Vec<String>),
}

impl StringOrList {
	/// Returns the value as a list of strings.
	pub fn to_list(&self) -> Vec<String> {
		match self {
			StringOrList::Empty => vec![],
			StringOrList::Single(s) => vec![s.clone()],
			StringOrList::List(v) => v.clone(),
		}
	}

	/// Returns whether the field holds no values.
	pub fn is_empty(&self) -> bool {
		match self {
			StringOrList::Empty => true,
			StringOrList::Single(s) => s.is_empty(),
			StringOrList::List(v) => v.is_empty(),
		}
	}
}

/// Labels: list or map form.
#[derive(Debug, Clone, Serialize, Default)]
#[serde(untagged)]
pub enum Labels {
	/// The field was absent.
	#[default]
	Empty,
	/// List form: `KEY=VALUE` entries.
	List(Vec<String>),
	/// Map form: key-value pairs.
	Map(IndexMap<String, String>),
}

impl<'de> Deserialize<'de> for Labels {
	fn deserialize<D: serde::Deserializer<'de>>(de: D) -> Result<Self, D::Error> {
		shape::read(de)
	}
}

impl<'de> Shape<'de> for Labels {
	const REASON: &'static str = shape::LABELS;

	fn absent<E: serde::de::Error>() -> Result<Self, E> {
		Ok(Labels::Empty)
	}

	fn list<A: SeqAccess<'de>>(list: A) -> Result<Self, A::Error> {
		shape::items(list).map(Labels::List)
	}

	fn mapping<A: MapAccess<'de>>(mapping: A) -> Result<Self, A::Error> {
		shape::entries::<String, A>(mapping).map(Labels::Map)
	}
}

impl Labels {
	/// Returns the labels as a key-value map, splitting list entries on the first `=`.
	pub fn to_map(&self) -> HashMap<String, String> {
		match self {
			Labels::Empty => HashMap::new(),
			Labels::List(list) => list
				.iter()
				.filter_map(|s| {
					let mut parts = s.splitn(2, '=');
					Some((
						parts.next()?.to_string(),
						parts.next().unwrap_or("").to_string(),
					))
				})
				.collect(),
			Labels::Map(m) => m.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
		}
	}

	/// Returns whether no labels are defined.
	pub fn is_empty(&self) -> bool {
		match self {
			Labels::Empty => true,
			Labels::List(v) => v.is_empty(),
			Labels::Map(m) => m.is_empty(),
		}
	}
}

/// `logging:` configuration: driver name and driver-specific options.
#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct LoggingConfig {
	/// Logging driver name; the runtime default is used if absent.
	/// podup overrides that: when the block also sets a positive `max-size`
	/// without a driver, podup pins `k8s-file`, because only that driver
	/// reads the typed size cap; without `max-size`, with a non-positive
	/// `max-size` (`0`, `-1`), or without a driver, the field stays None
	/// and the host's containers.conf default applies (#1895).
	#[serde(skip_serializing_if = "Option::is_none")]
	pub driver: Option<String>,
	/// Driver-specific options.
	#[serde(default, skip_serializing_if = "HashMap::is_empty")]
	pub options: HashMap<String, String>,
}

/// Kernel parameters: list (`["net.ipv4.ip_forward=1"]`) or map form.
#[derive(Debug, Clone, Serialize, Default)]
#[serde(untagged)]
pub enum Sysctls {
	/// The field was absent.
	#[default]
	Empty,
	/// List form: `key=value` entries.
	List(Vec<String>),
	/// Map form: kernel parameter keys to values.
	Map(IndexMap<String, serde_yaml::Value>),
}

impl<'de> Deserialize<'de> for Sysctls {
	fn deserialize<D: serde::Deserializer<'de>>(de: D) -> Result<Self, D::Error> {
		shape::read(de)
	}
}

impl<'de> Shape<'de> for Sysctls {
	const REASON: &'static str = shape::SYSCTLS;

	fn absent<E: serde::de::Error>() -> Result<Self, E> {
		Ok(Sysctls::Empty)
	}

	fn list<A: SeqAccess<'de>>(list: A) -> Result<Self, A::Error> {
		shape::items(list).map(Sysctls::List)
	}

	fn mapping<A: MapAccess<'de>>(mapping: A) -> Result<Self, A::Error> {
		shape::entries::<serde_yaml::Value, A>(mapping).map(Sysctls::Map)
	}
}

impl Sysctls {
	/// Returns the sysctls as a key-value map, stringifying scalar values.
	pub fn to_map(&self) -> HashMap<String, String> {
		match self {
			Sysctls::Empty => HashMap::new(),
			Sysctls::List(list) => list
				.iter()
				.filter_map(|s| {
					let mut parts = s.splitn(2, '=');
					let key = parts.next()?.to_string();
					let val = parts.next().unwrap_or("").to_string();
					Some((key, val))
				})
				.collect(),
			Sysctls::Map(m) => m
				.iter()
				.map(|(k, v)| {
					let s = match v {
						serde_yaml::Value::String(s) => s.clone(),
						serde_yaml::Value::Number(n) => n.to_string(),
						serde_yaml::Value::Bool(b) => b.to_string(),
						_ => String::new(),
					};
					(k.clone(), s)
				})
				.collect(),
		}
	}
}

// ---------------------------------------------------------------------------
// Unit tests
// ---------------------------------------------------------------------------

#[cfg(test)]
#[path = "primitives_tests.rs"]
mod tests;
