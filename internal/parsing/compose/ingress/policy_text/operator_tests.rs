//! The operator's policy file, as the effective policy keeps it: a host line
//! with no final newline stays a line of its own, and a comment never reads as
//! a set.

use super::{build_with_publish, project, public_lines, spec, USER};
use podup_ingress::packs;

#[test]
fn a_host_line_without_a_final_newline_stays_apart_from_the_public_port() {
	let text = build_with_publish(
		"127.0.0.1:18092",
		"podup-ingress 1\npublic-host www.example.com",
	);
	assert_eq!(public_lines(&text), ["public-port 18092"]);
	assert!(
		text.lines()
			.any(|line| line == "public-host www.example.com"),
		"{text}"
	);
}

#[test]
fn a_comment_that_names_a_set_writes_no_set() {
	let pack = packs::find("php", "1.0.0").expect("the php pack");
	let mut spec = spec();
	spec.pack = Some(crate::compose::types::PackChoice::Named(
		crate::compose::types::PackRef {
			name: "php".to_string(),
			version: "1.0.0".to_string(),
			digest: super::super::digest_of(pack.rules),
		},
	));
	let dir = project(&format!("{USER}# set scripts /evil.php\n"));
	let text = super::super::build("app", &spec, dir.path()).expect("the policy is written");
	assert!(text.contains("set scripts /index.php\n"), "{text}");
	assert!(
		!text
			.lines()
			.any(|line| line.trim_start().starts_with("set ") && line.contains("/evil.php")),
		"{text}"
	);
}
