//! Reading `build:`. The long form is read on its own, so that a refusal names
//! the key inside it, down to the entry of `args` or `labels`.

use indexmap::IndexMap;
use serde::de::value::MapAccessDeserializer;
use serde::de::{Error, MapAccess};
use serde::{Deserialize, Deserializer};
use std::collections::HashMap;

use super::super::shape::{self, Shape};
use super::super::{EnvVars, Labels, StringOrList, UlimitConfig};
use super::build::{BuildConfig, BuildSecret};

/// The keys of the long form, as [`BuildConfig::Config`] declares them.
#[derive(Deserialize)]
struct LongBuild {
	#[serde(default)]
	context: Option<String>,
	#[serde(default)]
	dockerfile: Option<String>,
	#[serde(default)]
	dockerfile_inline: Option<String>,
	#[serde(default)]
	args: EnvVars,
	#[serde(default)]
	target: Option<String>,
	#[serde(default)]
	cache_from: Vec<String>,
	#[serde(default)]
	cache_to: Vec<String>,
	#[serde(default)]
	labels: Labels,
	#[serde(default)]
	shm_size: Option<String>,
	#[serde(default)]
	network: Option<String>,
	#[serde(default)]
	platforms: Vec<String>,
	#[serde(default)]
	additional_contexts: HashMap<String, String>,
	#[serde(default)]
	no_cache: Option<bool>,
	#[serde(default)]
	no_cache_filter: StringOrList,
	#[serde(default)]
	pull: Option<bool>,
	#[serde(
		default,
		deserialize_with = "super::super::primitives::deserialize_extra_hosts"
	)]
	extra_hosts: Vec<String>,
	#[serde(default)]
	tags: Vec<String>,
	#[serde(default)]
	privileged: Option<bool>,
	#[serde(default, deserialize_with = "super::build_ssh::deserialize_ssh")]
	ssh: Vec<String>,
	#[serde(default)]
	secrets: Vec<BuildSecret>,
	#[serde(default)]
	ulimits: IndexMap<String, UlimitConfig>,
	#[serde(default)]
	isolation: Option<String>,
	#[serde(default)]
	entitlements: Vec<String>,
	#[serde(default)]
	provenance: Option<serde_yaml::Value>,
	#[serde(default)]
	sbom: Option<bool>,
}

impl<'de> Deserialize<'de> for BuildConfig {
	fn deserialize<D: Deserializer<'de>>(de: D) -> Result<Self, D::Error> {
		shape::read(de)
	}
}

impl<'de> Shape<'de> for BuildConfig {
	const REASON: &'static str = shape::BUILD;

	fn text<E: Error>(text: String) -> Result<Self, E> {
		Ok(BuildConfig::Context(text))
	}

	fn mapping<A: MapAccess<'de>>(mapping: A) -> Result<Self, A::Error> {
		let long = LongBuild::deserialize(MapAccessDeserializer::new(mapping))?;
		Ok(BuildConfig::Config {
			context: long.context,
			dockerfile: long.dockerfile,
			dockerfile_inline: long.dockerfile_inline,
			args: long.args,
			target: long.target,
			cache_from: long.cache_from,
			cache_to: long.cache_to,
			labels: long.labels,
			shm_size: long.shm_size,
			network: long.network,
			platforms: long.platforms,
			additional_contexts: long.additional_contexts,
			no_cache: long.no_cache,
			no_cache_filter: long.no_cache_filter,
			pull: long.pull,
			extra_hosts: long.extra_hosts,
			tags: long.tags,
			privileged: long.privileged,
			ssh: long.ssh,
			secrets: long.secrets,
			ulimits: long.ulimits,
			isolation: long.isolation,
			entitlements: long.entitlements,
			provenance: long.provenance,
			sbom: long.sbom,
		})
	}
}
