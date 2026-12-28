//! The effective text names each rule the operator turns off, with its reason, in one comment line
//! per rule, in the order of the operator's file. A reason cannot break its line.

use podup_ingress::policy::{Policy, Source, SourceKind};

use crate::compose::types::IngressSpec;

/// The declaration of a service that asks for a filter on port 8080.
fn spec() -> IngressSpec {
	IngressSpec {
		policy: "./ingress.policy".to_string(),
		port: 3000,
		publish: "127.0.0.1:8080".to_string(),
		pack: None,
		mem_limit: None,
		cpus: None,
	}
}

/// The effective text podup writes for a project holding a policy file of the given text.
fn build(policy: &str) -> String {
	let dir = tempfile::tempdir().expect("tempdir");
	std::fs::write(dir.path().join("ingress.policy"), policy).expect("write the policy");
	super::build("app", &spec(), dir.path()).expect("the declaration is accepted")
}

/// The lines of the text that name a disabled rule.
fn disabled(text: &str) -> Vec<&str> {
	text.lines()
		.filter(|line| line.starts_with("# disabled "))
		.collect()
}

#[test]
fn no_disabled_rule_adds_no_comment_line() {
	let text = build("podup-ingress 1\npublic-host www.example.com\n");
	assert!(disabled(&text).is_empty(), "{text}");
}

#[test]
fn one_disabled_rule_is_named_with_its_reason_before_the_identity() {
	let text = build(
		"podup-ingress 1\npublic-host www.example.com\nexcept base.source-map the source map is public\n",
	);
	assert_eq!(
		disabled(&text),
		["# disabled base.source-map: the source map is public"],
		"{text}"
	);
	let line = text
		.find("# disabled base.source-map")
		.expect("the comment line");
	let identity = text.find("identity ").expect("the identity line");
	assert!(line < identity, "{text}");
}

#[test]
fn two_disabled_rules_are_named_in_the_order_of_the_file() {
	let text = build(
		"podup-ingress 1\npublic-host www.example.com\nexcept base.trailing the trailing dot is used\nexcept base.source-map the source map is public\n",
	);
	assert_eq!(
		disabled(&text),
		[
			"# disabled base.trailing: the trailing dot is used",
			"# disabled base.source-map: the source map is public",
		],
		"{text}"
	);
}

#[test]
fn a_reason_with_control_bytes_and_a_backslash_is_escaped_on_its_line() {
	let text = build(
		"podup-ingress 1\npublic-host www.example.com\nexcept base.source-map a\u{7}b\\c\u{2028}d\n",
	);
	assert_eq!(
		disabled(&text),
		["# disabled base.source-map: a\\u{7}b\\\\c\\u{2028}d"],
		"{text}"
	);
	let head = &text[..text.find("identity ").expect("the identity line")];
	assert!(!head.contains('\u{7}'), "{head:?}");
	assert!(!head.contains('\u{2028}'), "{head:?}");
}

/// The policy of `count` rules, each denied and then excepted with `reason`.
fn many_excepted_rules(count: usize, reason: &str) -> String {
	let mut policy = String::from("podup-ingress 1\npublic-host www.example.com\n");
	for index in 0..count {
		policy.push_str(&format!("deny user.r{index} path=/unused\n"));
	}
	for index in 0..count {
		policy.push_str(&format!("except user.r{index} {reason}\n"));
	}
	policy
}

/// The error podup gives for the declaration of a project holding the policy.
fn refusal(policy: &str) -> String {
	let dir = tempfile::tempdir().expect("tempdir");
	std::fs::write(dir.path().join("ingress.policy"), policy).expect("write the policy");
	match super::build("app", &spec(), dir.path()) {
		Ok(text) => panic!("the declaration is accepted: {text}"),
		Err(error) => error.to_string(),
	}
}

/// The policy the filter reads from `text` as its one file.
fn parsed(text: &str) -> Policy {
	Policy::compose(&[Source {
		name: "text",
		text,
		kind: SourceKind::File,
	}])
	.expect("the text parses as a file")
}

#[test]
fn a_text_over_the_size_the_filter_reads_is_refused_at_load() {
	// Each escaped NUL of a reason is five bytes: the comment lines alone are
	// more than the filter's limit, while the operator's file is under its own.
	let reason = "\u{0}".repeat(200);
	let policy = many_excepted_rules(200, &reason);
	assert!(
		policy.len() < 65_536,
		"the operator file is under its limit"
	);
	let error = refusal(&policy);
	assert!(
		error.contains("effective policy: the file is too large"),
		"{error}"
	);
}

#[test]
fn a_text_under_the_size_the_filter_reads_builds_and_parses_as_a_file() {
	let reason = "\u{0}".repeat(200);
	let text = build(&many_excepted_rules(2, &reason));
	assert_eq!(disabled(&text).len(), 2, "{text}");
	assert_eq!(parsed(&text).excepted.len(), 2, "{text}");
}

#[test]
fn a_reason_with_awkward_bytes_adds_no_directive() {
	// The reason keeps a carriage return, a '#', a directive word and U+2028: none
	// of them may start a line of the text outside the comment of its rule.
	let reason = "a\rb # deny user.x path=/ identity evil\u{2028}listen 9 end";
	let text = build(&format!(
		"podup-ingress 1\npublic-host www.example.com\ndeny user.r0 path=/unused\nexcept user.r0 {reason}\n"
	));
	assert_eq!(disabled(&text).len(), 1, "{text}");
	let without_comments: String = text
		.lines()
		.filter(|line| !line.starts_with("# disabled "))
		.map(|line| format!("{line}\n"))
		.collect();
	assert_eq!(parsed(&text), parsed(&without_comments), "{text}");
	assert_eq!(parsed(&text).excepted.len(), 1, "{text}");
}
