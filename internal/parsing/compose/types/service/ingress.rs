//! The `x-podup-ingress:` declaration of a service: the filter podup places
//! in front of it.
//!
//! The declaration says what the filter needs and nothing about how it judges
//! a request: the policy file it reads, the port of the service it stands in
//! front of, the address it publishes on, the pack of rules it starts from,
//! and the limits it runs under.

use serde::{Deserialize, Serialize};

/// What a service declares with `x-podup-ingress:`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct IngressSpec {
	/// `policy:` is the path of the policy file, relative to the project
	/// directory.
	pub policy: String,
	/// `port:` is the port the service listens on inside its container.
	pub port: u16,
	/// `publish:` is the address and port the filter publishes on.
	pub publish: String,
	/// `pack:` names the pack of rules the filter starts from, or the word
	/// `none` for no pack at all. Absent means the baseline podup ships.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub pack: Option<PackChoice>,
	/// `mem_limit:` is the memory the filter is allowed.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub mem_limit: Option<String>,
	/// `cpus:` is the share of a CPU the filter is allowed.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub cpus: Option<String>,
}

/// The pack a service asks for: the word `none`, or a named pack.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(untagged)]
pub enum PackChoice {
	/// One word. The only word is `none`.
	Word(String),
	/// A named pack.
	Named(PackRef),
}

/// A named pack: the name it has, the version of it, and the digest its
/// rules are pinned to.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PackRef {
	/// `name:` is the pack's name.
	pub name: String,
	/// `version:` is the pack's version.
	pub version: String,
	/// `digest:` is the digest of the pack's rules, `sha256:` and 64 hex
	/// digits.
	pub digest: String,
}
