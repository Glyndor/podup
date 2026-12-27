//! Compose-shaped structures for the typed comparison. Their fields follow the
//! types of `internal/parsing/compose/types`, so that both libraries read a
//! document into the same shape. `V` is the untyped value of the library under
//! test, where a field holds one.

use std::collections::BTreeMap;
use std::fmt::Debug;

use serde::{Deserialize, Deserializer, Serialize};

// `umask` calls its value type through `Debug`, and the default of `Env` needs
// `Default`; serde infers neither from the field types, so the bound is written out.
#[derive(Debug, Deserialize, Serialize)]
#[serde(bound(deserialize = "V: Deserialize<'de> + Debug + Default"))]
pub(super) struct File<V> {
	version: Option<String>,
	name: Option<String>,
	#[serde(default)]
	include: Vec<String>,
	#[serde(default)]
	services: BTreeMap<String, Service<V>>,
	#[serde(default)]
	volumes: BTreeMap<String, Option<Volume<V>>>,
	#[serde(flatten)]
	extensions: BTreeMap<String, V>,
}

#[derive(Debug, Deserialize, Serialize)]
struct Volume<V> {
	driver: Option<String>,
	#[serde(default)]
	external: bool,
	#[serde(flatten)]
	unknown: BTreeMap<String, V>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(bound(deserialize = "V: Deserialize<'de> + Debug + Default"))]
struct Service<V> {
	image: Option<String>,
	command: Option<Command>,
	#[serde(default)]
	environment: Env<V>,
	#[serde(default)]
	ports: Vec<Port>,
	#[serde(default, deserialize_with = "mode")]
	mode: Option<u32>,
	deploy: Option<Deploy>,
	privileged: Option<bool>,
	cpus: Option<f64>,
	restart: Option<Restart>,
	healthcheck: Option<Health>,
	#[serde(default, deserialize_with = "umask::<_, V>")]
	umask: Option<String>,
	#[serde(default)]
	labels: BTreeMap<String, String>,
	#[serde(flatten)]
	unknown: BTreeMap<String, V>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(untagged)]
enum Command {
	Shell(String),
	Exec(Vec<String>),
}

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(untagged)]
enum Env<V> {
	#[default]
	Empty,
	List(Vec<String>),
	Map(BTreeMap<String, Option<V>>),
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(untagged)]
enum Port {
	Short(String),
	Long {
		target: u16,
		published: Option<String>,
	},
}

#[derive(Debug, Deserialize, Serialize)]
struct Deploy {
	replicas: Option<u32>,
	pids: Option<i64>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Restart {
	No,
	Always,
	OnFailure,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Health {
	test: Option<Command>,
	retries: Option<u8>,
	disable: Option<bool>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Raw {
	Int(u32),
	Str(String),
}

/// A file mode: an integer, or a string of octal digits with an optional `0o`.
fn mode<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<u32>, D::Error> {
	match Option::<Raw>::deserialize(deserializer)? {
		None => Ok(None),
		Some(Raw::Int(value)) => Ok(Some(value)),
		Some(Raw::Str(text)) => u32::from_str_radix(text.trim_start_matches("0o"), 8)
			.map(Some)
			.map_err(|why| serde::de::Error::custom(format!("invalid mode {text:?}: {why}"))),
	}
}

/// The umask as text: the debug text of the value, whatever its type.
fn umask<'de, D, V>(deserializer: D) -> Result<Option<String>, D::Error>
where
	D: Deserializer<'de>,
	V: Deserialize<'de> + Debug,
{
	let value = V::deserialize(deserializer)?;
	Ok(Some(format!("{value:?}")))
}
