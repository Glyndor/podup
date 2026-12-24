//! What the packs hold: the baseline that is shipped, the rules it carries and how it composes.

use super::*;
use crate::policy::{Clause, Form, PathTest, Policy, Source, SourceKind};

/// The policy of the operator the tests compose with the pack.
const P0: &str = "podup-ingress 1\nlisten 8080\nupstream app 3000\npublic-host www.example.com\n";

/// The operator's file as a source.
fn operator(text: &str) -> Source<'_> {
	Source {
		name: "operator",
		text,
		kind: SourceKind::File,
	}
}

/// The baseline as a source of its own kind.
fn baseline() -> Source<'static> {
	Source {
		name: "baseline",
		text: find("baseline", DEFAULT_BASELINE)
			.expect("the baseline is shipped")
			.rules,
		kind: SourceKind::Pack,
	}
}

#[test]
fn the_baseline_is_shipped() {
	let pack = find("baseline", "1.0.0").expect("the baseline is shipped");
	assert_eq!(pack.name, "baseline");
	assert_eq!(pack.version, "1.0.0");
	assert_eq!(pack.baseline, None);
	assert_eq!(DEFAULT_BASELINE, "1.0.0");
	assert!(
		PACKS
			.iter()
			.any(|other| other.name == "baseline" && other.version == "1.0.0"),
		"the baseline is not in the list of packs"
	);
}

#[test]
fn an_unknown_name_or_version_is_not_a_pack() {
	assert!(find("baseline", "1.0.1").is_none());
	assert!(find("php", "1.0.0").is_none());
	assert!(find("", "").is_none());
}

#[test]
fn the_rules_of_a_pack_begin_with_the_header() {
	for pack in PACKS {
		assert!(
			pack.rules.starts_with("podup-ingress 1\n"),
			"the rules of {} {} begin with something else",
			pack.name,
			pack.version
		);
	}
}

#[test]
fn the_baseline_composes_with_the_policy_of_the_operator() {
	let policy = Policy::compose(&[operator(P0), baseline()]).expect("the two compose");
	let ids: Vec<&str> = policy.denies.iter().map(|rule| rule.id.as_str()).collect();
	assert_eq!(
		ids,
		[
			"base.dot-segment",
			"base.double-encoding",
			"base.double-slash",
			"base.encoded-control",
			"base.encoded-separator",
			"base.env",
			"base.repository",
			"base.source-map",
			"base.trailing",
		]
	);
}

#[test]
fn every_rule_of_the_baseline_carries_the_clause_it_names() {
	let policy = Policy::compose(&[operator(P0), baseline()]).expect("the two compose");
	let mut clauses: Vec<(String, Clause)> = Vec::new();
	for rule in &policy.denies {
		for clause in &rule.clauses {
			clauses.push((rule.id.clone(), clause.clone()));
		}
	}
	assert_eq!(
		clauses,
		[
			(
				"base.dot-segment".to_string(),
				Clause::Form(Form::DotSegment)
			),
			(
				"base.double-encoding".to_string(),
				Clause::Form(Form::DoubleEncoding)
			),
			(
				"base.double-slash".to_string(),
				Clause::Form(Form::DoubleSlash)
			),
			(
				"base.encoded-control".to_string(),
				Clause::Form(Form::EncodedControl)
			),
			(
				"base.encoded-separator".to_string(),
				Clause::Form(Form::EncodedSeparator)
			),
			(
				"base.env".to_string(),
				Clause::Path(PathTest::SegmentPrefix, vec![".env".to_string()])
			),
			(
				"base.repository".to_string(),
				Clause::Path(
					PathTest::Segment,
					vec![".git".to_string(), ".svn".to_string(), ".hg".to_string()]
				)
			),
			(
				"base.source-map".to_string(),
				Clause::Path(PathTest::Suffix, vec![".map".to_string()])
			),
			(
				"base.trailing".to_string(),
				Clause::Form(Form::TrailingDotSpace)
			),
		]
	);
}

#[test]
fn the_baseline_alone_is_not_a_policy() {
	let error = Policy::compose(&[baseline()]).expect_err("a pack is not a whole policy");
	assert_eq!(error.reason, "listen is missing");
}

#[test]
fn an_excepted_rule_leaves_the_policy() {
	let text = format!("{P0}except base.env test\n");
	let policy = Policy::compose(&[operator(&text), baseline()]).expect("the two compose");
	assert!(
		policy.denies.iter().all(|rule| rule.id != "base.env"),
		"the excepted rule is still in the policy"
	);
	assert_eq!(
		policy.excepted,
		vec![("base.env".to_string(), "test".to_string())]
	);
	let ids: Vec<&str> = policy.denies.iter().map(|rule| rule.id.as_str()).collect();
	assert_eq!(
		ids,
		[
			"base.dot-segment",
			"base.double-encoding",
			"base.double-slash",
			"base.encoded-control",
			"base.encoded-separator",
			"base.repository",
			"base.source-map",
			"base.trailing",
		],
		"the eight rules that stay are not the ones left in order"
	);
}

#[test]
fn every_pack_names_a_baseline_that_is_shipped() {
	for pack in PACKS {
		let Some(version) = pack.baseline else {
			continue;
		};
		assert!(
			find("baseline", version).is_some(),
			"the pack {} {} names the baseline {}, which is not shipped",
			pack.name,
			pack.version,
			version
		);
	}
}

/// Pairs of a version that is close to the shipped one but is not it: a longer, shorter, suffixed or padded form.
const NEAR_VERSIONS: &[(&str, &str)] = &[
	("baseline", "1.0"),
	("baseline", "1"),
	("baseline", "1.0.0 "),
	("baseline", " 1.0.0"),
	("baseline", "1.0.0-rc1"),
	("baseline", "1.0.0.0"),
	("baseline", "1.0.0\n"),
	("baseline", ""),
	("baseline", "１.０.０"),
	("baseline", "1.0.0\u{301}"),
];

/// Pairs of a name that is close to the shipped one but is not it: another case, padded, or spelt with a combining mark.
const NEAR_NAMES: &[(&str, &str)] = &[
	("Baseline", "1.0.0"),
	("BASELINE", "1.0.0"),
	("baseline ", "1.0.0"),
	(" baseline", "1.0.0"),
	("base\u{301}line", "1.0.0"),
	("baselin", "1.0.0"),
	("\u{feff}baseline", "1.0.0"),
	("baseline\0", "1.0.0"),
	("", "1.0.0"),
];

#[test]
fn a_version_matches_only_exactly() {
	for (name, version) in NEAR_VERSIONS {
		assert!(
			find(name, version).is_none(),
			"find({name:?}, {version:?}) matched a pack"
		);
	}
}

#[test]
fn a_name_matches_as_written() {
	for (name, version) in NEAR_NAMES {
		assert!(
			find(name, version).is_none(),
			"find({name:?}, {version:?}) matched a pack"
		);
	}
}

#[test]
fn no_two_packs_share_a_name_and_a_version() {
	for (index, pack) in PACKS.iter().enumerate() {
		for other in &PACKS[index + 1..] {
			assert!(
				!(pack.name == other.name && pack.version == other.version),
				"the pack {} {} is listed twice",
				pack.name,
				pack.version
			);
		}
	}
}

#[test]
fn every_pack_composes_with_the_policy_of_the_operator() {
	for pack in PACKS {
		let source = Source {
			name: pack.name,
			text: pack.rules,
			kind: SourceKind::Pack,
		};
		assert!(
			Policy::compose(&[operator(P0), source]).is_ok(),
			"the pack {} {} does not compose with the policy of the operator",
			pack.name,
			pack.version
		);
	}
}

#[test]
fn the_baseline_writes_only_deny_and_strip_rules_and_one_strip() {
	let pack = find("baseline", "1.0.0").expect("the baseline is shipped");
	let lines: Vec<&str> = pack.rules.lines().skip(1).collect();
	for line in &lines {
		assert!(
			line.starts_with("deny ") || line.starts_with("strip "),
			"the baseline writes a line that is neither a deny nor a strip rule: {line:?}"
		);
	}
	let strips = lines
		.iter()
		.filter(|line| line.starts_with("strip "))
		.count();
	assert_eq!(
		strips, 1,
		"the baseline writes {strips} strip rules, not one"
	);
}

/// The fifteen headers that carry a client address the baseline strips, lower case.
const IDENTITY: [&str; 15] = [
	"client-ip",
	"true-client-ip",
	"cf-connecting-ip",
	"x-client-ip",
	"x-cluster-client-ip",
	"fly-client-ip",
	"fastly-client-ip",
	"x-original-forwarded-for",
	"x-originating-ip",
	"x-real-client-ip",
	"x-forwarded-client-ip",
	"x-envoy-external-address",
	"x-appengine-user-ip",
	"cloudfront-viewer-address",
	"cloudfront-forwarded-for",
];

#[test]
fn the_baseline_strips_exactly_the_fifteen_identity_headers() {
	let policy = Policy::compose(&[operator(P0), baseline()]).expect("the two compose");
	assert_eq!(
		policy.strips.len(),
		1,
		"the baseline strips in more than one rule"
	);
	let rule = &policy.strips[0];
	assert_eq!(rule.id, "base.client-identity");
	let mut headers: Vec<&str> = rule.headers.iter().map(String::as_str).collect();
	headers.sort_unstable();
	let mut want = IDENTITY;
	want.sort_unstable();
	assert_eq!(headers, want);
}

#[test]
fn an_exception_removes_the_strip_and_keeps_the_nine_deny_rules() {
	let text = format!("{P0}except base.client-identity test\n");
	let policy = Policy::compose(&[operator(&text), baseline()]).expect("the two compose");
	assert!(
		policy.strips.is_empty(),
		"the excepted strip rule is still in the policy"
	);
	let ids: Vec<&str> = policy.denies.iter().map(|rule| rule.id.as_str()).collect();
	assert_eq!(
		ids,
		[
			"base.dot-segment",
			"base.double-encoding",
			"base.double-slash",
			"base.encoded-control",
			"base.encoded-separator",
			"base.env",
			"base.repository",
			"base.source-map",
			"base.trailing",
		]
	);
	assert_eq!(
		policy.excepted,
		vec![("base.client-identity".to_string(), "test".to_string())]
	);
}

#[test]
fn the_rules_are_the_bytes_of_the_shipped_file() {
	let pack = find("baseline", "1.0.0").expect("the baseline is shipped");
	assert_eq!(
		pack.rules,
		include_str!("../packs/baseline/1.0.0/rules.policy"),
		"the rules of the baseline are not the bytes of its file"
	);
}

#[test]
fn the_rules_are_the_bytes_of_the_file_named_by_the_version() {
	for pack in PACKS {
		let path = format!(
			"{}/packs/{}/{}/rules.policy",
			env!("CARGO_MANIFEST_DIR"),
			pack.name,
			pack.version
		);
		let text = std::fs::read_to_string(&path)
			.unwrap_or_else(|error| panic!("{path} cannot be read: {error}"));
		assert_eq!(
			pack.rules, text,
			"the rules of {} {} are not the bytes of {path}",
			pack.name, pack.version
		);
	}
}

#[test]
fn the_rules_are_lf_text_without_trailing_blanks() {
	for pack in PACKS {
		assert!(
			!pack.rules.contains('\r'),
			"the rules of {} {} hold a carriage return",
			pack.name,
			pack.version
		);
		assert!(
			pack.rules.ends_with('\n'),
			"the rules of {} {} do not end with a newline",
			pack.name,
			pack.version
		);
		for line in pack.rules.lines() {
			assert!(
				!line.ends_with(' ') && !line.ends_with('\t'),
				"the rules of {} {} have a trailing blank: {line:?}",
				pack.name,
				pack.version
			);
		}
	}
}

#[test]
fn the_pack_composed_first_gives_the_same_nine_ids() {
	let policy = Policy::compose(&[baseline(), operator(P0)]).expect("the two compose");
	let ids: Vec<&str> = policy.denies.iter().map(|rule| rule.id.as_str()).collect();
	assert_eq!(
		ids,
		[
			"base.dot-segment",
			"base.double-encoding",
			"base.double-slash",
			"base.encoded-control",
			"base.encoded-separator",
			"base.env",
			"base.repository",
			"base.source-map",
			"base.trailing",
		]
	);
}
