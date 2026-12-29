//! The page `ingress-frameworks.md` holds the optional rules for Django, Laravel and
//! WordPress. Every rule line of a product's section is read by the policy parser,
//! over the packs that section names: a `deny` line gives a rule the policy holds, and
//! a `set` line gives values that a rule of the policy reads. Every product section
//! holds at least one rule block, so an empty page cannot pass.

use std::path::Path;

use podup_ingress::packs::{self, Pack};
use podup_ingress::policy::{Clause, Policy, Source, SourceKind};

/// The products of the page, each with the packs its section says to select.
const PRODUCTS: &[(&str, &[(&str, &str)])] = &[
	("Django", &[("baseline", "1.0.0")]),
	("Laravel", &[("baseline", "1.0.0"), ("php", "1.1.0")]),
	("WordPress", &[("baseline", "1.0.0"), ("php", "1.1.0")]),
];

/// The compose file's generated part: the header, the identity, the listener and the upstream.
const GENERATED: &str = "podup-ingress 1\nidentity web\nlisten 8080\nupstream web 80\n";

/// The operator's policy a rule is given: the header and a public host.
const POLICY: &str = "podup-ingress 1\npublic-host app.example.com\n";

/// A page of the `docs` folder of the source tree, with LF line ends.
fn doc(name: &str) -> String {
	let path = Path::new(env!("CARGO_MANIFEST_DIR"))
		.join("docs")
		.join(name);
	std::fs::read_to_string(&path)
		.unwrap_or_else(|error| panic!("{}: {error}", path.display()))
		.replace("\r\n", "\n")
}

/// The section of a page with the given heading: from its heading to the next second-level heading.
fn section_titled<'a>(page: &'a str, title: &str) -> &'a str {
	let heading = format!("{title}\n");
	page.split("\n## ")
		.find(|section| section.starts_with(&heading))
		.unwrap_or_else(|| panic!("the page has a section named {title}"))
}

/// The text blocks of a section, without their fences.
fn text_blocks(section: &str) -> Vec<&str> {
	const OPEN: &str = "```text\n";
	section
		.split(OPEN)
		.skip(1)
		.map(|rest| &rest[..rest.find("\n```").expect("the text block is closed")])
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

/// Whether a rule of the policy reads the given value as a path.
fn some_rule_reads(policy: &Policy, value: &str) -> bool {
	policy.denies.iter().any(|rule| {
		rule.clauses.iter().any(|clause| match clause {
			Clause::Path(_, values) => values.iter().any(|kept| kept == value),
			_ => false,
		})
	})
}

/// The policy the parser composes from the generated part, the packs a section names, and the operator's text.
fn compose_with_packs(packs_used: &[(&str, &str)], operator: &str) -> Policy {
	let found: Vec<&'static Pack> = packs_used
		.iter()
		.map(|(name, version)| packs::find(name, version).expect("the pack the page names ships"))
		.collect();
	let mut sources = vec![Source {
		name: "generated",
		text: GENERATED,
		kind: SourceKind::Generated,
	}];
	for pack in &found {
		sources.push(Source {
			name: pack.name,
			text: pack.rules,
			kind: SourceKind::Pack,
		});
	}
	sources.push(Source {
		name: "operator",
		text: operator,
		kind: SourceKind::User,
	});
	Policy::compose(&sources).unwrap_or_else(|error| panic!("the policy must compose: {error:?}"))
}

#[test]
fn every_rule_on_the_frameworks_page_is_read_by_the_parser() {
	let page = doc("ingress-frameworks.md");
	for (product, packs_used) in PRODUCTS {
		let section = section_titled(&page, product);
		for block in text_blocks(section) {
			let operator = format!("{POLICY}{block}\n");
			let policy = compose_with_packs(packs_used, &operator);
			for line in block.lines() {
				let mut words = line.split_ascii_whitespace();
				match words.next() {
					Some("deny") => {
						let id = words.next().expect("a deny line names its rule");
						assert!(
							held_ids(&policy).iter().any(|held| held == id),
							"{product}: the parser does not hold the rule {id} of `{line}`"
						);
					}
					Some("set") => {
						let _name = words.next().expect("a set line names its set");
						let values: Vec<&str> = words.collect();
						assert!(!values.is_empty(), "{product}: `{line}` gives no values");
						for value in values {
							assert!(
								some_rule_reads(&policy, value),
								"{product}: no rule of the policy reads {value} from `{line}`"
							);
						}
					}
					other => {
						panic!("{product}: a rule block holds {other:?}, not a deny or set line")
					}
				}
			}
		}
	}
}

#[test]
fn every_product_section_of_the_frameworks_page_has_a_rule_block() {
	let page = doc("ingress-frameworks.md");
	for (product, _) in PRODUCTS {
		let section = section_titled(&page, product);
		assert!(
			!text_blocks(section).is_empty(),
			"the {product} section of the page holds a rule block"
		);
	}
}
