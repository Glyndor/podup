//! The `x-podup-ingress:` declaration of a service: the filter podup places
//! in front of it.
//!
//! The declaration says what the filter needs and nothing about how it judges
//! a request: the policy file it reads, the port of the service it stands in
//! front of, the address it publishes on, the pack of rules it starts from,
//! and the limits it runs under.

use serde::{de::Error as _, Deserialize, Deserializer, Serialize};

use super::super::primitives::deserialize_opt_string_or_number;

/// What a service declares with `x-podup-ingress:`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct IngressSpec {
	/// `policy:` is the path of the policy file, relative to the project
	/// directory.
	pub policy: String,
	/// `port:` is the port the service listens on inside its container. A
	/// quoted number is read the same as an unquoted one.
	#[serde(deserialize_with = "deserialize_port")]
	pub port: u16,
	/// `publish:` is the address and port the filter publishes on. A number
	/// is read as text, and the checks of the parser refuse it.
	#[serde(deserialize_with = "deserialize_publish")]
	pub publish: String,
	/// `pack:` names the pack of rules the filter starts from, or the word
	/// `none` for no pack at all. Absent means the baseline podup ships.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub pack: Option<PackChoice>,
	/// `mem_limit:` is the memory the filter is allowed. An unquoted number is
	/// read as text, the way `cpus:` is.
	#[serde(
		default,
		deserialize_with = "deserialize_opt_string_or_number",
		skip_serializing_if = "Option::is_none"
	)]
	pub mem_limit: Option<String>,
	/// `cpus:` is the share of a CPU the filter is allowed. `0.5` and `"0.5"`
	/// are read the same.
	#[serde(
		default,
		deserialize_with = "deserialize_opt_string_or_number",
		skip_serializing_if = "Option::is_none"
	)]
	pub cpus: Option<String>,
}

/// `port:` as a YAML number or a quoted number.
fn deserialize_port<'de, D>(de: D) -> Result<u16, D::Error>
where
	D: Deserializer<'de>,
{
	#[derive(Deserialize)]
	#[serde(untagged)]
	enum NumberOrText {
		Number(u16),
		Text(String),
	}
	match NumberOrText::deserialize(de)? {
		NumberOrText::Number(port) => Ok(port),
		NumberOrText::Text(text) => {
			let text = text.trim();
			let parsed = match text.strip_prefix("0x") {
				Some(hex) => u16::from_str_radix(hex, 16),
				None => text.parse(),
			};
			parsed.map_err(|_| D::Error::custom("port must be a number from 1 to 65535"))
		}
	}
}

/// `publish:` as text. A YAML number is kept as its digits, so the parser
/// refuses `publish: 8080` with the message `publish` gets, and an empty or
/// null value is refused by the same check.
fn deserialize_publish<'de, D>(de: D) -> Result<String, D::Error>
where
	D: Deserializer<'de>,
{
	Ok(deserialize_opt_string_or_number(de)?.unwrap_or_default())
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
