//! `build.ssh`: the list form (`[default, key=/path]`) and the mapping form
//! (`{default: , key: /path}`), both read as the `id[=path]` entries that
//! `podman build --ssh` takes.

use indexmap::IndexMap;
use serde::de::{MapAccess, SeqAccess};

use super::super::shape::{self, Shape};
use serde::Deserialize;

/// The two shapes `build.ssh:` is written in.
enum Ssh {
	List(Vec<String>),
	Map(IndexMap<String, Option<String>>),
}

impl<'de> Deserialize<'de> for Ssh {
	fn deserialize<D: serde::Deserializer<'de>>(de: D) -> Result<Self, D::Error> {
		shape::read(de)
	}
}

impl<'de> Shape<'de> for Ssh {
	const REASON: &'static str = shape::SSH;

	fn list<A: SeqAccess<'de>>(list: A) -> Result<Self, A::Error> {
		shape::items(list).map(Ssh::List)
	}

	fn mapping<A: MapAccess<'de>>(mapping: A) -> Result<Self, A::Error> {
		shape::entries(mapping).map(Ssh::Map)
	}
}

pub(super) fn deserialize_ssh<'de, D>(de: D) -> Result<Vec<String>, D::Error>
where
	D: serde::Deserializer<'de>,
{
	Ok(match Ssh::deserialize(de)? {
		Ssh::List(v) => v,
		Ssh::Map(m) => m
			.into_iter()
			.map(|(id, path)| match path.filter(|p| !p.is_empty()) {
				Some(path) => format!("{id}={path}"),
				None => id,
			})
			.collect(),
	})
}

#[cfg(test)]
#[path = "build_ssh_tests.rs"]
mod tests;
