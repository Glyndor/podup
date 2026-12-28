//! The pages of the framework packs agree with the packs they describe. Every
//! test runs over each pack that extends a baseline, so a new framework pack is
//! covered without a change here: its page holds the digest of its rules, its
//! example loads through the reader and selects the pack, a wrong digest or a
//! wrong version is refused with the message the page quotes, the effective
//! policy holds every rule of the pack and of the baseline, and an `except` of
//! one rule leaves that rule out and keeps the others. The examples of the
//! nginx section of `php-deployment.md` and of the health check of `ingress.md`
//! load too, so a documented example that does not load fails.

use std::path::Path;

use podup_ingress::packs::{self, Pack};
use podup_ingress::policy::{normalise_host, Policy, Source, SourceKind};
use sha2::{Digest, Sha256};

use super::policy_text;
use super::tests::load_err;
use crate::compose::types::ComposeFile;
use crate::parse_str;

/// The operator's policy an example of a page is given: the header and a public host.
const POLICY: &str = "podup-ingress 1\npublic-host app.example.com\n";

/// A digest that no rules file has.
const ZERO_DIGEST: &str = "sha256:0000000000000000000000000000000000000000000000000000000000000000";

/// A version that no pack ships.
const UNKNOWN_VERSION: &str = "9.9.9";

/// The heading of the nginx section of `php-deployment.md`.
const NGINX_SECTION: &str = "Putting the ingress filter in front of nginx";

/// The heading of the section of `ingress.md` on quoted and unquoted values.
const QUOTING_SECTION: &str = "Quoted and unquoted values";

/// The heading of the health-check section of `ingress.md`.
const HEALTH_SECTION: &str = "Health checks that call by IP address";

/// The version of a pack as its numbers, so that `1.10.0` sorts after `1.9.0`.
fn version_key(pack: &Pack) -> Vec<u64> {
	pack.version
		.split('.')
		.map(|part| part.parse().expect("a pack version is dotted numbers"))
		.collect()
}

/// The framework packs: the newest version of each one that extends a baseline. A page
/// describes the newest version it selects, so the older versions still shipped are not tested
/// against that page.
fn framework_packs() -> Vec<&'static Pack> {
	let mut newest: Vec<&'static Pack> = Vec::new();
	for pack in packs::PACKS.iter().filter(|pack| pack.baseline.is_some()) {
		match newest.iter_mut().find(|kept| kept.name == pack.name) {
			Some(kept) if version_key(pack) > version_key(kept) => *kept = pack,
			Some(_) => {}
			None => newest.push(pack),
		}
	}
	newest
}

/// The baseline a framework pack extends.
fn baseline_of(pack: &Pack) -> &'static Pack {
	let version = pack.baseline.expect("a framework pack extends a baseline");
	packs::find("baseline", version).expect("the baseline the pack extends ships")
}

/// The sha256 of a pack's rules, written as a declaration writes a digest.
fn digest_of(pack: &Pack) -> String {
	let mut hasher = Sha256::new();
	hasher.update(pack.rules.as_bytes());
	let hex: String = hasher
		.finalize()
		.iter()
		.map(|byte| format!("{byte:02x}"))
		.collect();
	format!("sha256:{hex}")
}

/// A page of the `docs` folder of the source tree, with LF line ends (a Windows checkout gives CRLF, and the heading split needs LF).
fn doc(name: &str) -> String {
	let path = Path::new(env!("CARGO_MANIFEST_DIR"))
		.join("docs")
		.join(name);
	std::fs::read_to_string(&path)
		.unwrap_or_else(|error| panic!("{}: {error}", path.display()))
		.replace("\r\n", "\n")
}

/// The page of a pack: `docs/ingress-<name>.md` of the source tree.
fn page_of(pack: &Pack) -> String {
	doc(&format!("ingress-{}.md", pack.name))
}

/// The section of a page with the given heading: from its heading to the next second-level heading.
fn section_titled<'a>(page: &'a str, title: &str) -> &'a str {
	let heading = format!("{title}\n");
	page.split("\n## ")
		.find(|section| section.starts_with(&heading))
		.unwrap_or_else(|| panic!("the page has a section named {title}"))
}

/// The section of a page that selects the pack.
fn select_section(page: &str) -> &str {
	section_titled(page, "Select the pack")
}

/// The first YAML block of a section, without its fences.
fn yaml_block(section: &str) -> &str {
	const OPEN: &str = "```yaml\n";
	let start = section.find(OPEN).expect("the section has a YAML block") + OPEN.len();
	let rest = &section[start..];
	&rest[..rest.find("\n```").expect("the YAML block is closed")]
}

/// The first text block of a section, without its fences.
fn text_block(section: &str) -> &str {
	const OPEN: &str = "```text\n";
	let start = section.find(OPEN).expect("the section has a text block") + OPEN.len();
	let rest = &section[start..];
	&rest[..rest.find("\n```").expect("the text block is closed")]
}

/// The compose file of the example a page gives for a pack.
fn example_file(pack: &Pack) -> ComposeFile {
	let page = page_of(pack);
	parse_str(yaml_block(select_section(&page)))
		.unwrap_or_else(|error| panic!("{}: the example must parse: {error}", pack.name))
}

/// Loads an example beside an operator's policy file of the text `policy`, the way `podup up` reads them: returns the
/// compose file and the effective policy text the filter reads.
fn load_example(yaml: &str, policy: &str) -> Result<(ComposeFile, String), String> {
	let dir = tempfile::tempdir().map_err(|error| error.to_string())?;
	std::fs::write(dir.path().join("ingress.policy"), policy).map_err(|error| error.to_string())?;
	let path = dir.path().join("compose.yaml");
	std::fs::write(&path, yaml).map_err(|error| error.to_string())?;
	let file = crate::compose::parse_files_with_env_files_interp(&[path], &[], true)
		.map_err(|error| error.to_string())?;
	let spec = file
		.services
		.get("web")
		.and_then(|service| service.ingress.as_ref())
		.ok_or_else(|| "the example declares the filter".to_string())?;
	let text = policy_text::build("web", spec, dir.path()).map_err(|error| error.to_string())?;
	Ok((file, text))
}

/// The effective policy the filter reads for the example of `file`, over an operator's file of the text `policy`.
fn effective_text(file: &ComposeFile, policy: &str) -> String {
	let spec = file.services["web"]
		.ingress
		.as_ref()
		.expect("the example declares the filter");
	let dir = tempfile::tempdir().expect("a temporary directory");
	std::fs::write(dir.path().join("ingress.policy"), policy)
		.expect("the operator's file is written");
	policy_text::build("web", spec, dir.path()).expect("the effective policy is written")
}

/// The policy a text holds, composed as the filter composes the file it reads.
fn compose_text(text: &str) -> Policy {
	Policy::compose(&[Source {
		name: "policy",
		text,
		kind: SourceKind::File,
	}])
	.expect("the effective text is a policy")
}

/// The ids a rules file declares: the second word of each line that starts with `deny`, `strip`, `allow-method` or
/// `script`.
fn rule_ids(rules: &str) -> Vec<String> {
	rules
		.lines()
		.filter_map(|line| {
			let mut words = line.split_ascii_whitespace();
			match words.next() {
				Some("deny" | "strip" | "allow-method" | "script") => {
					words.next().map(str::to_string)
				}
				_ => None,
			}
		})
		.collect()
}

/// The ids of the rules a policy holds.
fn held_ids(policy: &Policy) -> Vec<String> {
	policy
		.denies
		.iter()
		.map(|rule| rule.id.clone())
		.chain(policy.strips.iter().map(|rule| rule.id.clone()))
		.chain(policy.methods.iter().map(|rule| rule.id.clone()))
		.chain(policy.scripts.iter().map(|rule| rule.id.clone()))
		.collect()
}

/// The ids of a framework pack's rules and of the baseline it extends.
fn all_ids(pack: &Pack) -> Vec<String> {
	let mut ids = rule_ids(pack.rules);
	ids.extend(rule_ids(baseline_of(pack).rules));
	ids
}

#[test]
fn every_framework_pack_has_a_page_that_holds_its_digest_in_the_example() {
	assert!(!framework_packs().is_empty(), "no framework pack ships");
	for pack in framework_packs() {
		let page = page_of(pack);
		assert!(
			yaml_block(select_section(&page)).contains(&digest_of(pack)),
			"{}: the example must hold the digest of the rules",
			pack.name
		);
	}
}

#[test]
fn the_example_of_each_page_loads_through_the_reader_and_selects_its_pack() {
	for pack in framework_packs() {
		let page = page_of(pack);
		let (file, text) = load_example(yaml_block(select_section(&page)), POLICY)
			.unwrap_or_else(|error| panic!("{}: the example must load: {error}", pack.name));
		assert!(file.services.contains_key("web-ingress"), "{}", pack.name);
		let label = format!(
			"\n# pack {} {} {}\n",
			pack.name,
			pack.version,
			digest_of(pack)
		);
		assert!(
			text.contains(&label),
			"{}: the example must select the pack\n{text}",
			pack.name
		);
	}
}

#[test]
fn the_nginx_example_of_the_php_deployment_page_loads_with_its_policy_and_selects_the_php_pack() {
	let page = doc("php-deployment.md");
	let section = section_titled(&page, NGINX_SECTION);
	let php = framework_packs()
		.into_iter()
		.find(|pack| pack.name == "php")
		.expect("the php pack ships");
	let (file, text) = load_example(yaml_block(section), text_block(section))
		.unwrap_or_else(|error| panic!("the nginx example must load: {error}"));
	assert!(file.services.contains_key("web-ingress"));
	let label = format!("\n# pack php {} {}\n", php.version, digest_of(php));
	assert!(
		text.contains(&label),
		"the nginx example must select the php pack\n{text}"
	);
	let policy = compose_text(&text);
	let host = normalise_host("app.example.com").expect("a host name");
	assert!(
		policy.hosts.contains(&host),
		"the nginx example must name its public host"
	);
}

#[test]
fn the_health_check_example_of_the_ingress_page_loads_and_passes_the_monitor_by_address() {
	let page = doc("ingress.md");
	let policy = text_block(section_titled(&page, HEALTH_SECTION));
	let pack = framework_packs()
		.into_iter()
		.next()
		.expect("a framework pack ships");
	let policy = compose_text(&effective_text(&example_file(pack), policy));
	for address in ["app.example.com", "203.0.113.7"] {
		let host = normalise_host(address).expect("a host");
		assert!(
			policy.hosts.contains(&host),
			"the health-check example must list {address}"
		);
	}
}

#[test]
fn another_digest_or_version_is_refused_with_the_message_the_page_quotes() {
	for pack in framework_packs() {
		let page = page_of(pack);
		let yaml = yaml_block(select_section(&page));
		let digest = digest_of(pack);

		let by_digest = yaml.replace(&digest, ZERO_DIGEST);
		assert_ne!(
			by_digest, yaml,
			"{}: the example names its digest",
			pack.name
		);
		let expected = format!(
			"service 'web' x-podup-ingress: pack {} {} has digest {digest}, not {ZERO_DIGEST}",
			pack.name, pack.version
		);
		assert_eq!(load_err(&by_digest), expected, "{}", pack.name);
		assert!(
			page.contains(&expected),
			"{}: the page must quote the message",
			pack.name
		);

		let by_version = yaml.replace(
			&format!("version: \"{}\"", pack.version),
			&format!("version: \"{UNKNOWN_VERSION}\""),
		);
		assert_ne!(
			by_version, yaml,
			"{}: the example names its version",
			pack.name
		);
		let expected = format!(
			"service 'web' x-podup-ingress: unknown pack {} {UNKNOWN_VERSION}",
			pack.name
		);
		assert_eq!(load_err(&by_version), expected, "{}", pack.name);
		assert!(
			page.contains(&expected),
			"{}: the page must quote the message",
			pack.name
		);
	}
}

#[test]
fn the_effective_policy_holds_every_rule_of_the_pack_and_of_the_baseline() {
	for pack in framework_packs() {
		let file = example_file(pack);
		assert!(
			!rule_ids(pack.rules).is_empty(),
			"{}: the pack has rules",
			pack.name
		);
		let held = held_ids(&compose_text(&effective_text(&file, POLICY)));
		for id in all_ids(pack) {
			assert!(
				held.contains(&id),
				"{}: the effective policy lacks {id}",
				pack.name
			);
		}
	}
}

#[test]
fn an_except_of_each_rule_of_the_pack_leaves_that_rule_out_and_keeps_the_others() {
	for pack in framework_packs() {
		let file = example_file(pack);
		let ids = all_ids(pack);
		for id in rule_ids(pack.rules) {
			let policy = format!("{POLICY}except {id} the test leaves this rule out\n");
			let effective = compose_text(&effective_text(&file, &policy));
			assert!(
				effective
					.excepted
					.iter()
					.any(|(excepted, _)| *excepted == id),
				"{}: {id} must be excepted",
				pack.name
			);
			let held = held_ids(&effective);
			assert!(!held.contains(&id), "{}: {id} is still in force", pack.name);
			for other in ids.iter().filter(|other| **other != id) {
				assert!(
					held.contains(other),
					"{}: {other} is left out with {id}",
					pack.name
				);
			}
		}
	}
}

#[test]
fn the_quoting_example_of_the_ingress_page_loads_with_its_port_unquoted_and_quoted() {
	let page = doc("ingress.md");
	let yaml = yaml_block(section_titled(&page, QUOTING_SECTION));
	load_example(yaml, POLICY).unwrap_or_else(|error| panic!("the example must load: {error}"));
	let quoted = yaml.replace("port: 8080", "port: \"8080\"");
	assert_ne!(quoted, yaml, "the example has a port to quote");
	load_example(&quoted, POLICY)
		.unwrap_or_else(|error| panic!("the quoted example must load: {error}"));
}
