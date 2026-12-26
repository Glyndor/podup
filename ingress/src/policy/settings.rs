//! The lines an operator writes to choose how the filter behaves. Each may be left out.

use podup_wire::host::normalise_host;

use super::clause::{is_token, is_value, PER_LINE_VALUES};
use super::{
	At, Draft, Forwarded, Log, LogFailure, LogFields, PolicyError, Proto, TableFull, Unlisted,
	Upgrade, MAX_PUBLIC_PORTS,
};
use crate::net::Net;

const MAX_HOSTS: usize = 256;
const MAX_TRUSTED: usize = 64;
const MAX_UPGRADES: usize = 32;

/// Applies one setting line to the draft. `Ok(false)` when the first word is not a setting.
pub(super) fn apply(draft: &mut Draft, at: &At, words: &[&str]) -> Result<bool, PolicyError> {
	match words.first().copied().unwrap_or_default() {
		"public-host" => public_host(draft, at, words),
		"public-port" => public_port(draft, at, words),
		"unlisted-host" => unlisted(draft, at, words),
		"trusted-proxy" => trusted(draft, at, words),
		"forwarded" => once(
			&mut draft.forwarded,
			at,
			words,
			"forwarded must be rewrite or keep",
			|word| match word {
				"rewrite" => Some(Forwarded::Rewrite),
				"keep" => Some(Forwarded::Keep),
				_ => None,
			},
		),
		"forwarded-proto" => once(
			&mut draft.proto,
			at,
			words,
			"forwarded-proto must be http or https",
			|word| match word {
				"http" => Some(Proto::Http),
				"https" => Some(Proto::Https),
				_ => None,
			},
		),
		"upgrade" => upgrade(draft, at, words),
		"limit" => limit(draft, at, words),
		"client-table-full" => once(
			&mut draft.table_full,
			at,
			words,
			"client-table-full must be refuse or allow",
			|word| match word {
				"refuse" => Some(TableFull::Refuse),
				"allow" => Some(TableFull::Allow),
				_ => None,
			},
		),
		"log" => once(
			&mut draft.log,
			at,
			words,
			"log must be off, refused or all",
			|word| match word {
				"off" => Some(Log::Off),
				"refused" => Some(Log::Refused),
				"all" => Some(Log::All),
				_ => None,
			},
		),
		"log-fields" => once(
			&mut draft.log_fields,
			at,
			words,
			"unknown log field",
			log_fields,
		),
		"log-failure" => once(
			&mut draft.log_failure,
			at,
			words,
			"log-failure must be drop or stop",
			|word| match word {
				"drop" => Some(LogFailure::Drop),
				"stop" => Some(LogFailure::Stop),
				_ => None,
			},
		),
		_ => return Ok(false),
	}?;
	Ok(true)
}

/// A setting of one word that may be written once.
fn once<T>(
	slot: &mut Option<T>,
	at: &At,
	words: &[&str],
	reason: &'static str,
	read: impl FnOnce(&str) -> Option<T>,
) -> Result<(), PolicyError> {
	let [name, word] = words else {
		return Err(at.error("wrong number of words"));
	};
	let value = read(word).ok_or_else(|| at.error(reason))?;
	if slot.replace(value).is_some() {
		return Err(at.error(format!("{name} is given twice")));
	}
	Ok(())
}

fn public_host(draft: &mut Draft, at: &At, words: &[&str]) -> Result<(), PolicyError> {
	let [_, word] = words else {
		return Err(at.error("wrong number of words"));
	};
	let host = normalise_host(word)
		.map_err(|_| at.error("a public host is a name or an address, without port or wildcard"))?;
	if draft.hosts.contains(&host) {
		return Err(at.error("public host given twice"));
	}
	if draft.hosts.len() >= MAX_HOSTS {
		return Err(at.error("too many public hosts"));
	}
	draft.hosts.push(host);
	Ok(())
}

/// One port by which clients reach the filter: a number from 1 to 65535, written once, at most `MAX_PUBLIC_PORTS` lines.
fn public_port(draft: &mut Draft, at: &At, words: &[&str]) -> Result<(), PolicyError> {
	let [_, word] = words else {
		return Err(at.error("wrong number of words"));
	};
	let port = word
		.bytes()
		.all(|b| b.is_ascii_digit())
		.then(|| word.parse::<u16>().ok())
		.flatten()
		.filter(|port| *port != 0)
		.ok_or_else(|| at.error("a public port is a number from 1 to 65535"))?;
	if draft.public_ports.contains(&port) {
		return Err(at.error("public port given twice"));
	}
	if draft.public_ports.len() >= MAX_PUBLIC_PORTS {
		return Err(at.error("too many public ports"));
	}
	draft.public_ports.push(port);
	Ok(())
}

fn unlisted(draft: &mut Draft, at: &At, words: &[&str]) -> Result<(), PolicyError> {
	once(
		&mut draft.unlisted,
		at,
		words,
		"unlisted-host must be 400, 403, 404, 421 or pass",
		|word| match word {
			"pass" => Some(Unlisted::Pass),
			"400" => Some(Unlisted::Status(400)),
			"403" => Some(Unlisted::Status(403)),
			"404" => Some(Unlisted::Status(404)),
			"421" => Some(Unlisted::Status(421)),
			_ => None,
		},
	)
}

fn trusted(draft: &mut Draft, at: &At, words: &[&str]) -> Result<(), PolicyError> {
	let [_, word] = words else {
		return Err(at.error("wrong number of words"));
	};
	let net = Net::parse(word).ok_or_else(|| at.error("not an address or network"))?;
	if draft.trusted.len() >= MAX_TRUSTED {
		return Err(at.error("too many trusted proxies"));
	}
	draft.trusted.push(net);
	Ok(())
}

fn upgrade(draft: &mut Draft, at: &At, words: &[&str]) -> Result<(), PolicyError> {
	let shape = "upgrade takes: allow PROTOCOLS [PREFIX...]";
	let [_, "allow", protocols, prefixes @ ..] = words else {
		return Err(at.error(shape));
	};
	let protocols = protocols.to_ascii_lowercase();
	if protocols.split(',').count() > PER_LINE_VALUES {
		return Err(at.error("too many values on one line"));
	}
	let protocols = if protocols == "any" {
		None
	} else if protocols.split(',').all(|p| is_token(p) && p != "any") {
		Some(protocols.split(',').map(str::to_string).collect())
	} else {
		return Err(at.error(shape));
	};
	if prefixes.len() > 32 {
		return Err(at.error("wrong number of words"));
	}
	if !prefixes.iter().all(|prefix| is_value(prefix)) {
		return Err(at.error("not a valid value"));
	}
	if prefixes.iter().any(|prefix| !prefix.starts_with('/')) {
		return Err(at.error("a path value starts with /"));
	}
	if draft.upgrades.len() >= MAX_UPGRADES {
		return Err(at.error("too many upgrade lines"));
	}
	draft.upgrades.push(Upgrade {
		protocols,
		prefixes: prefixes
			.iter()
			.map(|prefix| (*prefix).to_string())
			.collect(),
	});
	Ok(())
}

fn limit(draft: &mut Draft, at: &At, words: &[&str]) -> Result<(), PolicyError> {
	let [_, name, value] = words else {
		return Err(at.error("wrong number of words"));
	};
	draft
		.limits
		.set(name, value)
		.map_err(|reason| at.error(reason))
}

fn log_fields(word: &str) -> Option<LogFields> {
	let mut fields = LogFields::default();
	for name in word.split(',') {
		match name {
			"client" => fields.client = true,
			"method" => fields.method = true,
			"host" => fields.host = true,
			"path" => fields.path = true,
			_ => return None,
		}
	}
	Some(fields)
}

#[cfg(test)]
#[path = "settings_tests.rs"]
mod tests;
