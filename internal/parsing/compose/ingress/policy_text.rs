//! The effective policy of a generated filter: the text podup writes and the
//! program reads.
//!
//! The program reads one file and composes nothing. podup composes the
//! operator's rules with the pack the filter starts from and writes the text
//! the filter reads. The text is the header, the pack, the identity, the
//! listener, the upstream, the rules of the pack and the rules of the operator.

use std::collections::BTreeSet;
use std::path::Path;

use podup_ingress::packs;
use podup_ingress::policy::{normalise_host, Host, Policy, Source, SourceKind, MAX_PUBLIC_PORTS};

use crate::compose::types::{IngressSpec, PackChoice};
use crate::error::{ComposeError, Result};

use super::LISTEN;

/// The most bytes of the operator's policy file. The same bound the policy
/// parser applies to one source.
const MAX_POLICY_BYTES: usize = 65_536;

/// The pack the filter starts from.
struct Chosen {
	/// The pack as the `# pack` line names it: `baseline 1.0.0 sha256:<hex>`,
	/// or `none`.
	label: String,
	/// The pack as the identity names it: `baseline@1.0.0`.
	identity: String,
	/// The rules of the pack, and of the baseline it extends, with their
	/// header lines.
	rules: Vec<&'static str>,
	/// The name each of those rules is reported under.
	names: Vec<String>,
}

/// The effective policy of the filter of `svc`.
///
/// `base_dir` is the project directory: the policy path of the declaration
/// resolves against it.
pub(crate) fn build(svc: &str, spec: &IngressSpec, base_dir: &Path) -> Result<String> {
	// An address is refused too: the filter would call that address instead of the service.
	if !matches!(normalise_host(svc), Ok(Host::Name(_))) {
		return Err(refused(
			svc,
			"the filter calls the service by its name, and this name cannot be a host: it takes labels of 1 to 63 letters, digits, '-' or '_' that do not start or end with '-', and it cannot be a number or an address; rename the service",
		));
	}
	let published = published_ports(svc, spec)?;
	let operator = with_public_ports(read_policy(svc, spec, base_dir)?, &published, svc)?;
	let chosen = choose(svc, spec)?;
	// The values the operator writes replace the values the pack wrote for the
	// same name, so the pack's lines of those names are left out of the text.
	let replaced = written_sets(&operator);
	let mut pack_rules = String::new();
	for rules in &chosen.rules {
		pack_rules.push_str(&without_header(&without_replaced_sets(rules, &replaced)));
	}
	let body = format!(
		"listen {LISTEN}\nupstream {} {}\n{}{}",
		svc,
		spec.port,
		pack_rules,
		without_header(&operator)
	);
	let head = format!(
		"podup-ingress 1\n# pack {}\n{}",
		chosen.label,
		disabled_lines(&operator)
	);
	// The identity names the policy in the events of the filter: it changes
	// when any part of the text changes.
	let digest = sha256_hex(format!("{head}{body}").as_bytes());
	let identity = format!("{}:{}", chosen.identity, &digest[..12]);
	let text = format!("{head}identity {identity}\n{body}");

	// The sources are composed before the text is returned, so a policy that
	// cannot be served is refused at load time and not at the first request.
	let generated = format!(
		"podup-ingress 1\nidentity {identity}\nlisten {LISTEN}\nupstream {} {}\n",
		svc, spec.port
	);
	let mut sources: Vec<Source<'_>> = Vec::new();
	sources.push(Source {
		name: "generated",
		text: &generated,
		kind: SourceKind::Generated,
	});
	for (index, rules) in chosen.rules.iter().enumerate() {
		sources.push(Source {
			name: &chosen.names[index],
			text: rules,
			kind: SourceKind::Pack,
		});
	}
	sources.push(Source {
		name: "policy",
		text: &operator,
		kind: SourceKind::User,
	});
	Policy::compose(&sources).map_err(|error| refused(svc, &error.to_string()))?;
	// The filter reads the written text as one file, with the limits of a file.
	// The lines of the disabled rules are escaped and longer than their reasons,
	// so the text is composed again: podup accepts exactly what the filter accepts.
	Policy::compose(&[Source {
		name: "effective policy",
		text: &text,
		kind: SourceKind::File,
	}])
	.map_err(|error| refused(svc, &error.to_string()))?;
	Ok(text)
}

/// The fixed host port by which clients reach the filter: the port of the
/// address the declaration publishes. The declaring service gives up its
/// `ports:` (the declaration refuses them), so this is the only public port of
/// the service.
fn published_ports(svc: &str, spec: &IngressSpec) -> Result<Vec<u16>> {
	let address = spec
		.publish
		.parse::<std::net::SocketAddr>()
		.map_err(|_| refused(svc, "publish must be IP:PORT with an explicit IP address"))?;
	Ok(vec![address.port()])
}

/// The operator's policy with a `public-port` line for each of the `published`
/// ports that the operator does not write itself, in order. A published port
/// that finds no room among the `MAX_PUBLIC_PORTS` lines is refused, naming the
/// port: the filter must not publish on a port the policy does not admit.
fn with_public_ports(mut operator: String, published: &[u16], svc: &str) -> Result<String> {
	// An empty file is refused by the parser as it is, at its first line; the
	// lines podup adds would be refused at a line the operator did not write.
	if operator.is_empty() {
		return Ok(operator);
	}
	let declared = declared_public_ports(&operator);
	let room = MAX_PUBLIC_PORTS.saturating_sub(declared.len());
	let missing: Vec<u16> = published
		.iter()
		.copied()
		.filter(|port| !declared.contains(port))
		.collect();
	if let Some(port) = missing.get(room) {
		return Err(refused(
			svc,
			&format!(
				"the publish port {port} needs a public-port line, and the policy already holds {MAX_PUBLIC_PORTS} public-port lines, the most it takes; remove one of them or write public-port {port} in its place"
			),
		));
	}
	let written: Vec<u16> = missing;
	if !written.is_empty() && !operator.ends_with('\n') {
		operator.push('\n');
	}
	for port in written {
		operator.push_str("public-port ");
		operator.push_str(&port.to_string());
		operator.push('\n');
	}
	Ok(operator)
}

/// The ports the operator's `public-port` lines name, in the order they are written.
fn declared_public_ports(text: &str) -> Vec<u16> {
	text.lines()
		.filter_map(|line| {
			let words: Vec<&str> = code_of(line).split_ascii_whitespace().collect();
			if words.first() == Some(&"public-port") {
				words.get(1)?.parse::<u16>().ok()
			} else {
				None
			}
		})
		.collect()
}

/// The operator's policy file, read whole.
///
/// The path comes from the compose file, so the read refuses what is not a
/// regular file: a device never ends, a pipe waits for a writer, and a link
/// names a file the project did not write. The read stops at the bound, so a
/// file that is larger is refused without being held in memory.
fn read_policy(svc: &str, spec: &IngressSpec, base_dir: &Path) -> Result<String> {
	let path = base_dir.join(&spec.policy);
	let (bytes, _mode) = crate::filesystem::read_capped_with_mode(&path, MAX_POLICY_BYTES as u64)
		.map_err(|error| match error.kind() {
		std::io::ErrorKind::InvalidData => refused(svc, "the policy file is too large"),
		_ => refused(svc, &format!("cannot read the policy file: {error}")),
	})?;
	String::from_utf8(bytes).map_err(|_| refused(svc, "the policy file is not text"))
}

/// The pack the filter starts from: the baseline podup ships when the
/// declaration names none, no pack at all when it says `none`, and the named
/// pack when it names one.
fn choose(svc: &str, spec: &IngressSpec) -> Result<Chosen> {
	match &spec.pack {
		None => {
			let Some(pack) = packs::find("baseline", packs::DEFAULT_BASELINE) else {
				return Err(refused(svc, "the baseline podup ships is missing"));
			};
			Ok(Chosen {
				label: format!("{} {} {}", pack.name, pack.version, digest_of(pack.rules)),
				identity: format!("{}@{}", pack.name, pack.version),
				rules: vec![pack.rules],
				names: vec![format!("{} {}", pack.name, pack.version)],
			})
		}
		Some(PackChoice::Word(word)) if word == "none" => Ok(Chosen {
			label: "none".to_string(),
			identity: "none@-".to_string(),
			rules: Vec::new(),
			names: Vec::new(),
		}),
		Some(PackChoice::Word(_)) => {
			Err(refused(svc, "pack must be none or {name, version, digest}"))
		}
		Some(PackChoice::Named(reference)) => {
			let Some(pack) = packs::find(&reference.name, &reference.version) else {
				return Err(refused(
					svc,
					&format!("unknown pack {} {}", reference.name, reference.version),
				));
			};
			let digest = digest_of(pack.rules);
			if digest != reference.digest {
				return Err(refused(
					svc,
					&format!(
						"pack {} {} has digest {}, not {}",
						reference.name, reference.version, digest, reference.digest
					),
				));
			}
			// A framework pack extends the baseline it names: both are
			// composed, the baseline first.
			let mut rules = Vec::new();
			let mut names = Vec::new();
			if let Some(version) = pack.baseline {
				let Some(baseline) = packs::find("baseline", version) else {
					return Err(refused(svc, &format!("unknown pack baseline {version}")));
				};
				rules.push(baseline.rules);
				names.push(format!("baseline {version}"));
			}
			rules.push(pack.rules);
			names.push(format!("{} {}", pack.name, pack.version));
			Ok(Chosen {
				label: format!("{} {} {}", pack.name, pack.version, digest),
				identity: format!("{}@{}", pack.name, pack.version),
				rules,
				names,
			})
		}
	}
}

/// The digest of a pack's own rules: `sha256:` and the hex of the sha256.
fn digest_of(rules: &str) -> String {
	format!("sha256:{}", sha256_hex(rules.as_bytes()))
}

/// The hex of the sha256 of `bytes`.
fn sha256_hex(bytes: &[u8]) -> String {
	use sha2::{Digest, Sha256};
	let mut hasher = Sha256::new();
	hasher.update(bytes);
	hasher
		.finalize()
		.iter()
		.map(|byte| format!("{byte:02x}"))
		.collect()
}

/// The names of the sets the operator writes in `text`.
fn written_sets(text: &str) -> BTreeSet<String> {
	let mut names = BTreeSet::new();
	for line in text.lines() {
		let words: Vec<&str> = code_of(line).split_ascii_whitespace().collect();
		if words.first() == Some(&"set") {
			if let Some(name) = words.get(1) {
				names.insert((*name).to_string());
			}
		}
	}
	names
}

/// The rules of a pack without the `set` lines of the names the operator
/// writes: the operator's values replace the pack's.
fn without_replaced_sets(rules: &str, replaced: &BTreeSet<String>) -> String {
	let mut out = String::new();
	for line in rules.lines() {
		let words: Vec<&str> = code_of(line).split_ascii_whitespace().collect();
		let written_by_operator = words.first() == Some(&"set")
			&& words.get(1).is_some_and(|name| replaced.contains(*name));
		if written_by_operator {
			continue;
		}
		out.push_str(line);
		out.push('\n');
	}
	out
}

/// The text of a source without its header line.
fn without_header(text: &str) -> String {
	let mut out = String::new();
	for line in text.lines() {
		if is_header(line) {
			continue;
		}
		out.push_str(line);
		out.push('\n');
	}
	out
}

/// One comment line per rule the operator turns off, in the order of the
/// file: the rule's id and the reason it gave. The comment is the one place
/// the effective text shows a disabled rule, so the reason is escaped.
fn disabled_lines(operator: &str) -> String {
	let mut out = String::new();
	for line in operator.lines() {
		let words: Vec<&str> = code_of(line).split_ascii_whitespace().collect();
		if words.first() != Some(&"except") {
			continue;
		}
		let Some(id) = words.get(1) else {
			continue;
		};
		let reason = words[2..].join(" ");
		out.push_str(&format!("# disabled {id}: {}\n", escaped(&reason)));
	}
	out
}

/// The reason with each control byte, line separator and backslash written
/// as an escape. The escape cannot be confused with the reason's own text,
/// and no raw byte can end the comment line early.
fn escaped(reason: &str) -> String {
	let mut out = String::new();
	for c in reason.chars() {
		if c == '\\' {
			out.push_str("\\\\");
		} else if c.is_control() || c == '\u{2028}' || c == '\u{2029}' {
			out.push_str(&format!("\\u{{{:x}}}", c as u32));
		} else {
			out.push(c);
		}
	}
	out
}

/// True for the line that names the policy version.
fn is_header(line: &str) -> bool {
	code_of(line).split_ascii_whitespace().collect::<Vec<_>>() == ["podup-ingress", "1"]
}

/// The line without its comment: a `#` that begins a word starts the
/// comment, one inside a word is part of a value.
fn code_of(raw: &str) -> &str {
	let bytes = raw.as_bytes();
	for (index, byte) in bytes.iter().enumerate() {
		if *byte == b'#' && (index == 0 || matches!(bytes[index - 1], b' ' | b'\t')) {
			return &raw[..index];
		}
	}
	raw
}

/// A refusal about one declaration, named after the service that carries it.
fn refused(svc: &str, reason: &str) -> ComposeError {
	ComposeError::Invalid(format!(
		"service '{}' x-podup-ingress: {reason}",
		crate::error::sanitize_name(svc)
	))
}

#[cfg(test)]
#[path = "policy_text/tests.rs"]
mod tests;

#[cfg(test)]
#[path = "policy_text/public_port_tests.rs"]
mod public_port_tests;

#[cfg(test)]
#[path = "policy_text/pack_order_tests.rs"]
mod pack_order_tests;

#[cfg(test)]
#[path = "policy_text/disabled_tests.rs"]
mod disabled_tests;

#[cfg(test)]
#[path = "policy_text/digest_tests.rs"]
mod digest_tests;
