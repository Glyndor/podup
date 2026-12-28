//! Reads the command as written; a wrapper script can hide the server, so no finding is not
//! proof that there is none.
//! A network that is not internal lets a container out; it does not publish a port on the host.

use podup::compose::types::{Command, ComposeFile, PortMapping, Service};

use super::{finding, Finding};

/// A command prefix to recognize and words that disqualify that command.
struct Server {
	words: &'static [&'static str],
	unless: &'static [&'static str],
}

const SERVERS: &[Server] = &[
	Server {
		words: &["vite"],
		unless: &["build", "preview", "optimize"],
	},
	Server {
		words: &["next", "dev"],
		unless: &[],
	},
	Server {
		words: &["astro", "dev"],
		unless: &[],
	},
	Server {
		words: &["webpack", "serve"],
		unless: &[],
	},
	Server {
		words: &["webpack-dev-server"],
		unless: &[],
	},
	Server {
		words: &["ng", "serve"],
		unless: &[],
	},
	Server {
		words: &["nuxt", "dev"],
		unless: &[],
	},
	Server {
		words: &["nuxi", "dev"],
		unless: &[],
	},
	Server {
		words: &["remix", "dev"],
		unless: &[],
	},
	Server {
		words: &["react-router", "dev"],
		unless: &[],
	},
	Server {
		words: &["php", "artisan", "serve"],
		unless: &[],
	},
	Server {
		words: &["flask", "run"],
		unless: &[],
	},
	Server {
		words: &["rails", "server"],
		unless: &[],
	},
];

fn basename(word: &str) -> &str {
	word.rsplit('/').next().unwrap_or(word)
}

fn assignment(word: &str) -> bool {
	word.split_once('=').is_some_and(|(name, _)| {
		!name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
	})
}

/// Options that take their value as the next word (`npx --package next dev`,
/// `yarn --cwd app vite`), so the value is skipped with the option.
const VALUE_OPTIONS: &[&str] = &[
	"-p",
	"--package",
	"-c",
	"--call",
	"--cwd",
	"--filter",
	"-F",
	"-C",
	"--dir",
	"--prefix",
];

/// Skips a runner's options starting at `i`, and returns the position of the
/// first word that is not one. An option whose value is missing at the end of
/// the words is skipped without its value; the result never passes the end.
fn skip_options(words: &[String], mut i: usize) -> usize {
	while let Some(word) = words.get(i).filter(|w| w.starts_with('-')) {
		i += if VALUE_OPTIONS.contains(&word.as_str()) {
			2
		} else {
			1
		};
	}
	i.min(words.len())
}

fn skip_prefix(words: &[String]) -> &[String] {
	let mut i = 0;
	while i < words.len() && assignment(&words[i]) {
		i += 1;
	}
	match words.get(i).map(|w| basename(w)) {
		Some("npx" | "bunx" | "yarn" | "exec") => i = skip_options(words, i + 1),
		Some("pnpm" | "bun") => {
			let verb = skip_options(words, i + 1);
			if words.get(verb).is_some_and(|w| w == "exec" || w == "x") {
				i = skip_options(words, verb + 1);
			}
		}
		_ => {}
	}
	&words[i.min(words.len())..]
}

fn matches_server(words: &[String]) -> Option<Vec<String>> {
	let words = skip_prefix(words);
	let head = words.first()?;
	let mut normalized = words.to_vec();
	normalized[0] = basename(head).to_string();
	if normalized[0] == "node" && normalized.get(1).is_some() {
		let script = basename(&normalized[1])
			.trim_end_matches(".mjs")
			.trim_end_matches(".js")
			.to_string();
		normalized.splice(0..2, [script]);
	}
	// `unless` words count only as the subcommand, the word right after the
	// server's name: `vite build` is not a dev server, but `vite ./app` (the
	// project root) and `vite --outDir build` (a value, not a subcommand) are.
	let subcommand = normalized.get(1).map(String::as_str);
	SERVERS.iter().find_map(|server| {
		let starts_with = normalized.len() >= server.words.len()
			&& normalized
				.iter()
				.map(String::as_str)
				.zip(server.words.iter().copied())
				.all(|(word, expected)| word == expected);
		let excluded = subcommand.is_some_and(|arg| server.unless.contains(&arg));
		(starts_with && !excluded).then(|| match subcommand {
			Some(arg @ ("dev" | "serve")) if server.words == ["vite"] => {
				vec!["vite".into(), arg.into()]
			}
			_ => server.words.iter().map(|s| s.to_string()).collect(),
		})
	})
}

fn shell_segments(text: &str) -> Vec<Vec<String>> {
	let mut segments = Vec::new();
	let mut part = String::new();
	let mut quote = None;
	let mut escaped = false;
	for c in text.chars() {
		if escaped {
			part.push(c);
			escaped = false;
			continue;
		}
		if c == '\\' && quote != Some('\'') {
			part.push(c);
			escaped = true;
			continue;
		}
		if let Some(q) = quote {
			part.push(c);
			if c == q {
				quote = None;
			}
			continue;
		}
		if c == '\'' || c == '"' {
			quote = Some(c);
			part.push(c);
			continue;
		}
		if c == ';' || c == '&' || c == '|' {
			if let Ok(words) = podup::compose::types::command::split_words(&part) {
				segments.push(words);
			}
			part.clear();
			continue;
		}
		part.push(c);
	}
	if let Ok(words) = podup::compose::types::command::split_words(&part) {
		segments.push(words);
	}
	segments
}

fn command_words(command: &Command) -> Vec<String> {
	match command {
		Command::Exec(words) => words.clone(),
		Command::Shell(text) => {
			podup::compose::types::command::split_words(text).unwrap_or_default()
		}
	}
}

pub(super) fn started(service: &Service) -> Vec<Vec<String>> {
	let mut words = service
		.entrypoint
		.as_ref()
		.map(command_words)
		.unwrap_or_default();
	words.extend(
		service
			.command
			.as_ref()
			.map(command_words)
			.unwrap_or_default(),
	);
	let shell = words
		.first()
		.is_some_and(|w| matches!(basename(w), "sh" | "bash" | "ash"))
		&& words.get(1).is_some_and(|w| w == "-c");
	if shell {
		words
			.get(2)
			.map(|text| shell_segments(text))
			.unwrap_or_default()
	} else if words.is_empty() {
		Vec::new()
	} else {
		vec![words]
	}
}

fn server_match(parts: &[Vec<String>]) -> Option<Vec<String>> {
	parts.iter().find_map(|part| matches_server(part))
}

fn package_script(words: &[String]) -> Option<&str> {
	let mut i = 0;
	while words.get(i).is_some_and(|word| assignment(word)) {
		i += 1;
	}
	if words.get(i).is_some_and(|word| basename(word) == "exec") {
		i += 1;
	}
	let program = words.get(i).map(|word| basename(word))?;
	if !["npm", "pnpm", "yarn", "bun"].contains(&program) {
		return None;
	}
	i += 1;
	if words
		.get(i)
		.is_some_and(|word| word == "run" || word == "run-script")
	{
		i += 1;
	} else if program == "npm" {
		return None;
	}
	words
		.get(i)
		.map(String::as_str)
		.filter(|script| ["dev", "develop", "start:dev", "serve"].contains(script))
}

/// The host port (`None` when the engine assigns it) and the host address
/// (empty when every interface is meant) of one `ports:` entry.
fn port_host(port: &PortMapping) -> (Option<String>, String) {
	let none_if_empty = |text: &str| (!text.is_empty()).then(|| text.to_string());
	match port {
		PortMapping::Short(spec) => {
			let body = spec.split('/').next().unwrap_or(spec);
			let (address, host) = if let Some(rest) = body.strip_prefix('[') {
				match rest.split_once("]:") {
					Some((address, mapping)) => (
						address.to_string(),
						mapping.split(':').next().unwrap_or("").to_string(),
					),
					None => (String::new(), String::new()),
				}
			} else {
				let parts: Vec<_> = body.split(':').collect();
				match parts.as_slice() {
					// `5173` alone is the container port: the host port is the engine's.
					[_] => (String::new(), String::new()),
					[host, _] => (String::new(), (*host).to_string()),
					[address, host, _] => ((*address).to_string(), (*host).to_string()),
					_ => (String::new(), String::new()),
				}
			};
			(none_if_empty(&host), address)
		}
		PortMapping::Long {
			published, host_ip, ..
		} => (
			published
				.as_ref()
				.and_then(|p| none_if_empty(&p.as_str_val())),
			host_ip
				.as_deref()
				.map(unbracket)
				.unwrap_or_default()
				.to_string(),
		),
	}
}

/// An IPv6 address written as `[::1]` in the short form or as `::1` in the
/// long form names the same address.
fn unbracket(address: &str) -> &str {
	address
		.strip_prefix('[')
		.and_then(|rest| rest.strip_suffix(']'))
		.unwrap_or(address)
}

fn loopback(address: &str) -> bool {
	let address = unbracket(address);
	address == "localhost"
		|| address == "::1"
		|| address
			.parse::<std::net::Ipv4Addr>()
			.is_ok_and(|ip| ip.is_loopback())
}

fn reported(
	service_name: &str,
	service: &Service,
	check: &'static str,
	server: Option<Vec<String>>,
	want_loopback: bool,
) -> Vec<Finding> {
	let Some(server) = server else {
		return Vec::new();
	};
	service
		.ports
		.iter()
		.filter_map(|port| {
			let (host, address) = port_host(port);
			if loopback(&address) != want_loopback {
				return None;
			}
			let published = match &host {
				Some(host) => format!("port {host}"),
				None => "a host port the engine assigns".to_string(),
			};
			let address_text = if address.is_empty() {
				"on every interface".to_string()
			} else {
				format!("on {address}")
			};
			let reason = if want_loopback {
				format!(
					"runs the development server `{}` and publishes {published} on {address}: \
				only this host reaches it, and so does any page open in its browser",
					server.join(" ")
				)
			} else {
				format!(
					"runs the development server `{}` and publishes {published} {address_text}; \
				development servers are not made to face a network, so remove the port or build for \
				production",
					server.join(" ")
				)
			};
			Some(finding(service_name, check, &reason))
		})
		.collect()
}

/// Finds published ports for a development server in the command as written.
pub fn check_dev_server_published(
	name: &str,
	service: &Service,
	_file: &ComposeFile,
) -> Vec<Finding> {
	reported(
		name,
		service,
		"dev_server_published",
		server_match(&started(service)),
		false,
	)
}

/// Finds loopback published ports for a development server in the command as written.
pub fn check_dev_server_on_loopback(
	name: &str,
	service: &Service,
	_file: &ComposeFile,
) -> Vec<Finding> {
	reported(
		name,
		service,
		"dev_server_on_loopback",
		server_match(&started(service)),
		true,
	)
}

/// Finds published ports for a development package script whose command is unknown.
pub fn check_dev_script_unknown(
	name: &str,
	service: &Service,
	_file: &ComposeFile,
) -> Vec<Finding> {
	let parts = started(service);
	if server_match(&parts).is_some() || service.ports.is_empty() {
		return Vec::new();
	}
	let Some(script) = parts.iter().find_map(|part| package_script(part)) else {
		return Vec::new();
	};
	let reason = format!(
		"runs the package script `{script}`, which this file does not show: \
		if it starts a development server, its published ports expose it"
	);
	vec![finding(name, "dev_script_unknown", &reason)]
}

#[cfg(test)]
#[path = "tests/dev_server_tests.rs"]
mod tests;
