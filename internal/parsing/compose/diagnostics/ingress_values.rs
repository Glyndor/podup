//! Named refusals for the `x-podup-ingress:` values serde can only report as
//! "failed to parse compose file".
//!
//! Serde reports an untagged-enum mismatch (`port: 65536`, `port: "abc"`) or a
//! type mismatch (`pack: {version: 1.0}`) without a service or a key, so the
//! operator cannot tell which line to change. This pass runs only after the
//! typed parse has refused the document. It reads the merged, interpolated
//! document and names the first refused value, by service and key, with what
//! to write instead. A document that loads never reaches it.
//!
//! The values themselves are never echoed in the message.

use serde_yaml::Value;

const INGRESS_KEY: &str = "x-podup-ingress";

const PORT_REFUSAL: &str = "port must be a number from 1 to 65535, for example port: 3000";
const PACK_VERSION_REFUSAL: &str =
	"pack version must be a quoted string, for example version: \"1.0\"";

/// The message for the first service whose `x-podup-ingress:` names a value
/// the typed model refuses, or `None` when no such value is found.
pub(crate) fn ingress_refusal(document: &Value) -> Option<String> {
	let services = document.get("services")?.as_mapping()?;
	for (name, service) in services {
		let (Some(name), Some(ingress)) = (
			name.as_str(),
			service.get(INGRESS_KEY).and_then(Value::as_mapping),
		) else {
			continue;
		};
		let refusal = port_refusal(ingress).or_else(|| pack_version_refusal(ingress));
		if let Some(refusal) = refusal {
			let who = crate::error::sanitize_name(name);
			return Some(format!("service '{who}' {INGRESS_KEY}: {refusal}"));
		}
	}
	None
}

/// `port:` is a whole number from 0 to 65535, or text that reads as one.
/// A missing port is left to serde, which names the missing field.
fn port_refusal(ingress: &serde_yaml::Mapping) -> Option<&'static str> {
	let port = ingress.get("port")?;
	let accepted = match port {
		Value::Number(number) => number.as_u64().is_some_and(|p| p <= u64::from(u16::MAX)),
		Value::String(text) => reads_as_port(text),
		_ => false,
	};
	(!accepted).then_some(PORT_REFUSAL)
}

/// The text rule of `port:`, as the typed model reads it: decimal, or `0x`
/// and hexadecimal, within 16 bits. `port: 0x10` is a valid port.
fn reads_as_port(text: &str) -> bool {
	let text = text.trim();
	match text.strip_prefix("0x") {
		Some(hex) => u16::from_str_radix(hex, 16).is_ok(),
		None => text.parse::<u16>().is_ok(),
	}
}

/// `pack: {version: ...}` takes a string. A number or a boolean is refused,
/// because `1.0` reads as the float 1 and loses its second digit.
fn pack_version_refusal(ingress: &serde_yaml::Mapping) -> Option<&'static str> {
	let version = ingress.get("pack")?.as_mapping()?.get("version")?;
	matches!(version, Value::Number(_) | Value::Bool(_)).then_some(PACK_VERSION_REFUSAL)
}

#[cfg(test)]
#[path = "ingress_values_tests.rs"]
mod tests;
