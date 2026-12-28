//! A framework pack is composed after the baseline it extends, and the header
//! names it with its digest and the identity with its version and a short
//! digest.

use crate::compose::types::{IngressSpec, PackChoice, PackRef};
use podup_ingress::packs;

/// The declaration of a service that asks for the php pack, with its digest.
fn php_spec() -> IngressSpec {
	let pack = packs::find("php", "1.0.0").expect("the php pack");
	IngressSpec {
		policy: "./ingress.policy".to_string(),
		port: 3000,
		publish: "127.0.0.1:8080".to_string(),
		pack: Some(PackChoice::Named(PackRef {
			name: "php".to_string(),
			version: "1.0.0".to_string(),
			digest: super::digest_of(pack.rules),
		})),
		mem_limit: None,
		cpus: None,
	}
}

#[test]
fn the_php_pack_is_chosen_with_the_baseline_it_extends_before_its_own_rules() {
	let pack = packs::find("php", "1.0.0").expect("the php pack");
	let baseline = packs::find("baseline", packs::DEFAULT_BASELINE).expect("the baseline");
	let chosen = super::choose("app", &php_spec()).expect("the php pack is chosen");
	assert_eq!(chosen.rules, vec![baseline.rules, pack.rules]);
}

#[test]
fn the_php_rules_follow_the_baseline_rules_in_the_effective_text() {
	let pack = packs::find("php", "1.0.0").expect("the php pack");
	let baseline = packs::find("baseline", packs::DEFAULT_BASELINE).expect("the baseline");
	let dir = tempfile::tempdir().expect("tempdir");
	std::fs::write(
		dir.path().join("ingress.policy"),
		"podup-ingress 1\npublic-host www.example.com\n",
	)
	.expect("write the policy");
	let text = super::build("app", &php_spec(), dir.path()).expect("the policy is written");
	let first_line = |rules: &str| {
		rules
			.lines()
			.find(|line| {
				!line.trim().is_empty()
					&& !line.starts_with('#')
					&& !line.starts_with("podup-ingress")
			})
			.expect("the rules have a line of their own")
			.to_string()
	};
	let baseline_at = text
		.find(&first_line(baseline.rules))
		.expect("the baseline rules are in the text");
	let php_at = text
		.find(&first_line(pack.rules))
		.expect("the php rules are in the text");
	assert!(baseline_at < php_at, "{text}");
}

#[test]
fn the_header_names_the_php_pack_with_its_digest() {
	let pack = packs::find("php", "1.0.0").expect("the php pack");
	let dir = tempfile::tempdir().expect("tempdir");
	std::fs::write(
		dir.path().join("ingress.policy"),
		"podup-ingress 1\npublic-host www.example.com\n",
	)
	.expect("write the policy");
	let text = super::build("app", &php_spec(), dir.path()).expect("the policy is written");
	let header = format!(
		"podup-ingress 1\n# pack php 1.0.0 {}\n",
		super::digest_of(pack.rules)
	);
	assert!(text.starts_with(&header), "{text}");
}

#[test]
fn the_identity_is_the_php_version_and_twelve_hex_digits_of_the_text() {
	let dir = tempfile::tempdir().expect("tempdir");
	std::fs::write(
		dir.path().join("ingress.policy"),
		"podup-ingress 1\npublic-host www.example.com\n",
	)
	.expect("write the policy");
	let text = super::build("app", &php_spec(), dir.path()).expect("the policy is written");
	let identity = text
		.lines()
		.find_map(|line| line.strip_prefix("identity php@1.0.0:"))
		.expect("the identity names the php pack");
	assert_eq!(identity.len(), 12, "{text}");
	assert!(
		identity
			.bytes()
			.all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
		"{identity}"
	);
}
