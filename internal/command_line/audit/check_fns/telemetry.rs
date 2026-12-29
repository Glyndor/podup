//! A service whose image or build is known to report usage to its maker, and
//! that does not turn the report off. Informational: it reads the compose file
//! and the build folder only, runs nothing and connects nowhere. The products
//! and their switches are listed in `telemetry_table`.
//!
//! An image is matched by its repository. A build is matched by the package
//! its `package.json` lists, or by the image its Containerfile starts from.

use std::collections::HashMap;
use std::io::Read;
use std::path::Path;

use podup::compose::types::{EgressRule, Service};
use podup_egress::rules::{normalise_host, Host};

use super::super::HostContext;
use super::package_json::{lists_dependency, open_regular, PACKAGE_LIMIT};
use super::telemetry_table::{Product, Seen, PRODUCTS};
use super::{check_undeclared_outbound, finding, Finding};

const CHECK: &str = "telemetry_enabled";

/// The repository of an image reference: no digest, no tag, lowercase.
pub(super) fn repository(reference: &str) -> String {
	let without_digest = reference.split('@').next().unwrap_or(reference);
	let base = without_digest.rfind('/').map_or(0, |slash| slash + 1);
	let name_end = without_digest[base..]
		.find(':')
		.map_or(without_digest.len(), |colon| base + colon);
	without_digest[..name_end].to_ascii_lowercase()
}

/// Whether the repository is the entry, or ends with `/` and the entry.
fn names_repository(repo: &str, entry: &str) -> bool {
	repo == entry
		|| repo
			.strip_suffix(entry)
			.is_some_and(|rest| rest.ends_with('/'))
}

/// Whether the value turns the report off, comparing without case.
fn turns_off(value: &str, off: &str) -> bool {
	value.eq_ignore_ascii_case(off)
		|| (off == "1" && value.eq_ignore_ascii_case("true"))
		|| (off == "true" && value.eq_ignore_ascii_case("1"))
}

/// Whether the map sets the product's switch to the off value.
fn turns_off_in(map: &HashMap<String, Option<String>>, product: &Product) -> bool {
	map.get(product.variable).is_some_and(|value| {
		value
			.as_deref()
			.is_some_and(|value| turns_off(value, product.off))
	})
}

/// Whether the service's `environment` sets the product's switch to the off value.
fn turned_off(service: &Service, product: &Product) -> bool {
	turns_off_in(&service.environment.to_map(), product)
}

/// Whether the service's `environment` sets the product's switch at all.
fn set_in_environment(service: &Service, product: &Product) -> bool {
	service.environment.to_map().contains_key(product.variable)
}

/// The port the report goes to: HTTPS.
const REPORT_PORT: u16 = 443;

/// Whether an allowed host covers the destination as the egress proxy decides:
/// the same name, or under `*.` any name below it, never the domain itself. None
/// when the allowed host cannot be read as a name.
fn covers(allowed: &str, destination: &str) -> Option<bool> {
	let (body, wildcard) = allowed
		.strip_prefix("*.")
		.map_or((allowed, false), |rest| (rest, true));
	let domain = match normalise_host(body) {
		Ok(Host::Name(name)) => name,
		Ok(Host::Address(_)) => return Some(false),
		Err(_) => return None,
	};
	Some(if wildcard {
		destination
			.strip_suffix(domain.as_str())
			.and_then(|rest| rest.strip_suffix('.'))
			.is_some_and(|rest| !rest.is_empty())
	} else {
		destination == domain
	})
}

/// Whether one egress rule lets the report through: its host covers the
/// destination, on the report's port. A rule that cannot be read counts as
/// allowing, so the finding is kept rather than silenced.
fn allows(rule: &EgressRule, host: &str) -> bool {
	let (allowed, on_port) = match (&rule.host, &rule.tcp) {
		(Some(allowed), _) => (
			allowed.as_str(),
			rule.ports.is_empty() || rule.ports.contains(&REPORT_PORT),
		),
		(None, Some(tcp)) => match tcp.rsplit_once(':') {
			Some((allowed, port)) => (
				allowed,
				port.parse::<u16>()
					.ok()
					.is_none_or(|port| port == REPORT_PORT),
			),
			None => return true,
		},
		(None, None) => return true,
	};
	match covers(allowed, host) {
		Some(covered) => covered && on_port,
		None => true,
	}
}

fn runs_reason(product: &Product) -> String {
	let host = product
		.reports_to
		.map_or(String::new(), |host| format!(" ({host})"));
	format!(
		"runs {}, which reports usage to its maker{host} unless told not to: set `{}={}` in `environment`, or declare `x-podup-egress` with only the destinations the service needs (see {})",
		product.name, product.variable, product.off, product.source
	)
}

/// The reason for an image product, or nothing when the service is not one, or
/// is silent: `environment` turns the switch off, or an `env_file` sets it while
/// `environment` does not set it at all, or the service has no route beyond the
/// project, or its declared egress does not reach the host.
fn image_reason(
	name: &str,
	product: &Product,
	repos: &[&str],
	host: &HostContext<'_>,
) -> Option<String> {
	let service = host.written;
	let repo = repository(service.image.as_deref()?);
	if !repos.iter().any(|entry| names_repository(&repo, entry)) {
		return None;
	}
	if turned_off(service, product)
		|| (!service.env_file.is_empty() && !set_in_environment(service, product))
	{
		return None;
	}
	match &service.egress {
		Some(rules) => {
			let reports_to = product.reports_to?;
			if !rules.iter().any(|rule| allows(rule, reports_to)) {
				return None;
			}
		}
		None => {
			if check_undeclared_outbound(name, service, host.file).is_empty() {
				return None;
			}
		}
	}
	Some(runs_reason(product))
}

/// The word without one pair of matching quotes around it.
fn unquote(word: &str) -> &str {
	match word.as_bytes() {
		[first, .., last] if first == last && (*first == b'"' || *first == b'\'') => {
			&word[1..word.len() - 1]
		}
		_ => word,
	}
}

/// Whether a `NAME=value` word sets the product's variable to the off value. The
/// name must match whole, so a longer name with the variable inside it does not.
fn assigns_off(word: &str, product: &Product) -> bool {
	word.split_once('=').is_some_and(|(name, value)| {
		name == product.variable && turns_off(unquote(value), product.off)
	})
}

/// Whether the words of an `ENV` or `ARG` line set the variable to the off value,
/// as `NAME=value` pairs or as `NAME value`, quoted or not.
fn env_sets_off(rest: &str, product: &Product) -> bool {
	let mut words = rest.split_whitespace();
	let Some(first) = words.next() else {
		return false;
	};
	if first.contains('=') {
		return std::iter::once(first)
			.chain(words)
			.any(|word| assigns_off(word, product));
	}
	first == product.variable
		&& words
			.next()
			.is_some_and(|value| turns_off(unquote(value), product.off))
}

/// Whether the words of a `RUN` line put `NAME=value` in front of a command, with
/// the variable set to the off value. Leading `--` flags are skipped; an
/// assignment with no command after it does not count.
fn run_sets_off(rest: &str, product: &Product) -> bool {
	let words: Vec<&str> = rest
		.split_whitespace()
		.skip_while(|word| word.starts_with("--"))
		.collect();
	let assignments = words.iter().take_while(|word| word.contains('=')).count();
	assignments > 0
		&& assignments < words.len()
		&& words[..assignments]
			.iter()
			.any(|word| assigns_off(word, product))
}

/// Whether the Containerfile turns the product's report off: an `ENV` or `ARG`
/// line with the off value, a `RUN` line that carries it in front of a command,
/// or an `ARG` line without a value when `args_off` (the build's `args` give the
/// variable the off value).
fn sets_off(containerfile: &str, product: &Product, args_off: bool) -> bool {
	containerfile.lines().any(|line| {
		let trimmed = line.trim_start();
		let (keyword, rest) = trimmed
			.split_once(char::is_whitespace)
			.unwrap_or((trimmed, ""));
		match keyword.to_ascii_uppercase().as_str() {
			"ENV" => env_sets_off(rest, product),
			"ARG" if rest.trim() == product.variable => args_off,
			"ARG" => env_sets_off(rest, product),
			"RUN" => run_sets_off(rest, product),
			_ => false,
		}
	})
}

/// The image a `FROM` line starts from, skipping flags such as `--platform`.
fn from_image(line: &str) -> Option<&str> {
	let mut words = line.split_whitespace();
	if !words.next()?.eq_ignore_ascii_case("FROM") {
		return None;
	}
	words.find(|word| !word.starts_with("--"))
}

/// The text of a file inside the build context, at most `PACKAGE_LIMIT` bytes.
fn read_text(path: &Path) -> Option<String> {
	let mut text = String::new();
	open_regular(path)?
		.take(PACKAGE_LIMIT + 1)
		.read_to_string(&mut text)
		.ok()?;
	(text.len() as u64 <= PACKAGE_LIMIT).then_some(text)
}

/// The Containerfile the build names, else `Containerfile`, else `Dockerfile`.
fn containerfile(dir: &Path, dockerfile: Option<&str>) -> Option<String> {
	let names: Vec<&str> = match dockerfile {
		Some(name) => vec![name],
		None => vec!["Containerfile", "Dockerfile"],
	};
	names
		.into_iter()
		.find_map(|name| read_text(&dir.join(name)))
}

/// The reason for a build product, or nothing when the build is not one, is
/// silent, or its Containerfile cannot be read.
fn build_reason(product: &Product, service: &Service, base_dir: &Path) -> Option<String> {
	let build = service.build.as_ref()?;
	let dir = base_dir.join(build.context());
	let text = match build.dockerfile_inline() {
		Some(inline) => inline.to_string(),
		None => containerfile(&dir, build.dockerfile())?,
	};
	let args_off = turns_off_in(&build.args().to_map(), product);
	if sets_off(&text, product, args_off) {
		return None;
	}
	let uses = match product.seen {
		Seen::Dependency(dependency) => lists_dependency(&dir, dependency),
		Seen::BaseImage(base) => text.lines().any(|line| {
			from_image(line).is_some_and(|image| names_repository(&repository(image), base))
		}),
		Seen::Image(_) => false,
	};
	if !uses {
		return None;
	}
	Some(format!(
		"builds with {}, whose build reports usage to its maker unless told not to: add `ENV {}={}` to the Containerfile before the build step (see {})",
		product.name, product.variable, product.off, product.source
	))
}

/// Finds a service whose image or build reports usage to its maker, with the
/// report not turned off.
pub fn check_telemetry_enabled(name: &str, host: &HostContext<'_>) -> Vec<Finding> {
	PRODUCTS
		.iter()
		.filter_map(|product| {
			let reason = match product.seen {
				Seen::Image(repos) => image_reason(name, product, repos, host),
				Seen::Dependency(_) | Seen::BaseImage(_) => {
					build_reason(product, host.written, host.base_dir)
				}
			}?;
			Some(finding(name, CHECK, &reason))
		})
		.collect()
}

#[cfg(test)]
#[path = "tests/telemetry_tests.rs"]
mod tests;
