//! The handles of a document: what they resolve to, what a new document sees
//! of them, and how the tags of the nodes share the prefixes of the table.

use super::*;
use crate::limits::Limits;
use crate::parser::{Event, EventKind, Parser};

/// The whole text of a resolved tag, as bytes.
fn full(tag: Option<Tag>) -> Option<Vec<u8>> {
	tag.map(|tag| tag.to_bytes())
}

#[test]
fn g01_undeclared_handle_resolves_to_nothing() {
	let table = TagTable::default();
	assert_eq!(full(table.resolve("!e!", b"a".to_vec())), None);
}

#[test]
fn g02_empty_handle_is_the_whole_tag() {
	let table = TagTable::default();
	assert_eq!(full(table.resolve("", b"!".to_vec())), Some(b"!".to_vec()));
	assert_eq!(
		full(table.resolve("", b"x:y".to_vec())),
		Some(b"x:y".to_vec())
	);
}

#[test]
fn g03_defaults_resolve_the_two_standard_handles() {
	let mut table = TagTable::default();
	table.add_defaults();
	assert_eq!(
		full(table.resolve("!", b"t".to_vec())),
		Some(b"!t".to_vec())
	);
	assert_eq!(
		full(table.resolve("!!", b"str".to_vec())),
		Some(b"tag:yaml.org,2002:str".to_vec())
	);
}

#[test]
fn g04_a_handle_is_declared_once() {
	let mut table = TagTable::default();
	assert!(table.declare("!e!", b"x:"));
	assert!(!table.declare("!e!", b"y:"));
	assert_eq!(
		full(table.resolve("!e!", b"a".to_vec())),
		Some(b"x:a".to_vec())
	);
}

#[test]
fn g05_a_declared_default_handle_is_kept() {
	let mut table = TagTable::default();
	assert!(table.declare("!!", b"z:"));
	table.add_defaults();
	assert_eq!(
		full(table.resolve("!!", b"str".to_vec())),
		Some(b"z:str".to_vec())
	);
}

#[test]
fn g06_a_declared_primary_handle_is_kept() {
	let mut table = TagTable::default();
	assert!(table.declare("!", b"y:"));
	table.add_defaults();
	assert_eq!(
		full(table.resolve("!", b"a".to_vec())),
		Some(b"y:a".to_vec())
	);
}

#[test]
fn g07_clearing_forgets_the_handles_of_the_last_document() {
	let mut table = TagTable::default();
	assert!(table.declare("!e!", b"x:"));
	table.clear();
	assert_eq!(full(table.resolve("!e!", b"a".to_vec())), None);
	assert!(table.declare("!e!", b"y:"));
}

#[test]
fn g08_clearing_forgets_the_defaults_too() {
	let mut table = TagTable::default();
	table.add_defaults();
	table.clear();
	assert_eq!(full(table.resolve("!!", b"str".to_vec())), None);
}

#[test]
fn g09_many_handles_each_resolve_at_once() {
	let mut table = TagTable::default();
	for n in 0..20_000 {
		assert!(table.declare(&format!("!h{n}!"), b"p"));
	}
	assert_eq!(
		full(table.resolve("!h19999!", b"s".to_vec())),
		Some(b"ps".to_vec())
	);
}

#[test]
fn g10_every_tag_of_a_handle_shares_its_prefix() {
	let mut table = TagTable::default();
	table.declare("!e!", b"x:");
	let one = table.resolve("!e!", b"a".to_vec());
	let two = table.resolve("!e!", b"b".to_vec());
	assert_eq!(full(one.clone()), Some(b"x:a".to_vec()));
	assert_eq!(full(two.clone()), Some(b"x:b".to_vec()));
	assert!(one
		.zip(two)
		.is_some_and(|(one, two)| one.shares_prefix_with(&two)));
}

#[test]
fn g11_a_prefix_of_one_mebibyte_is_held_once() {
	let mut table = TagTable::default();
	table.declare("!e!", &vec![b'p'; 1 << 20]);
	let tags: Vec<Tag> = (0..10_000)
		.filter_map(|_| table.resolve("!e!", b"n".to_vec()))
		.collect();
	assert_eq!(tags.len(), 10_000);
	let first = tags.first().expect("a tag");
	assert!(tags.iter().all(|tag| tag.shares_prefix_with(first)));
	// The table and the 10,000 tags are the only holders of the one prefix.
	assert_eq!(
		table
			.prefixes
			.get("!e!")
			.map(|prefix| Arc::strong_count(&prefix.bytes)),
		Some(10_001)
	);
}

#[test]
fn g12_a_tag_keeps_its_prefix_after_the_table_forgets_it() {
	let mut table = TagTable::default();
	table.declare("!e!", b"x:");
	let tag = table.resolve("!e!", b"a".to_vec());
	table.clear();
	assert!(table.declare("!e!", b"y:"));
	assert_eq!(full(tag), Some(b"x:a".to_vec()));
}

#[test]
fn g13_equality_compares_the_whole_tag() {
	let mut table = TagTable::default();
	table.declare("!e!", b"x:");
	let declared = table.resolve("!e!", b"a".to_vec());
	let verbatim = Some(Tag::verbatim(b"x:a"));
	assert_eq!(declared, verbatim);
	assert_ne!(
		table.resolve("!e!", b"b".to_vec()),
		Some(Tag::verbatim(b"x:a"))
	);
}

/// The tags of the scalars of `input`, in the order the parser gives them.
fn scalar_tags(input: &str) -> Vec<Tag> {
	let mut parser = Parser::new(input, Limits::default());
	let mut tags = Vec::new();
	while let Ok(Some(Event { kind, .. })) = parser.next_event() {
		if let EventKind::Scalar { tag: Some(tag), .. } = kind {
			tags.push(tag);
		}
	}
	tags
}

#[test]
fn g14_a_long_prefix_is_held_once_in_the_events_of_a_document() {
	let input = format!(
		"%TAG !e! {}\n---\n[{}]\n",
		"a".repeat(1 << 20),
		"!e!x,".repeat(10_000)
	);
	let tags = scalar_tags(&input);
	assert_eq!(tags.len(), 10_000);
	let first = tags.first().expect("a tag");
	assert!(tags.iter().all(|tag| tag.shares_prefix_with(first)));
	assert_eq!(first.to_bytes().len(), (1 << 20) + 1);
}

#[test]
fn g15_two_documents_keep_the_prefixes_they_declare() {
	let tags = scalar_tags("%TAG !e! x:\n---\n!e!a 1\n...\n%TAG !e! y:\n---\n!e!a 2\n");
	let texts: Vec<Vec<u8>> = tags.iter().map(|tag| tag.to_bytes()).collect();
	assert_eq!(texts, vec![b"x:a".to_vec(), b"y:a".to_vec()]);
}

/// The defaults come back after the table is cleared: a document that follows
/// one that declared nothing of its own sees the two standard handles.
#[test]
fn g16_defaults_come_back_after_clear() {
	let mut table = TagTable::default();
	table.add_defaults();
	table.clear();
	table.add_defaults();
	assert_eq!(
		full(table.resolve("!!", b"str".to_vec())),
		Some(b"tag:yaml.org,2002:str".to_vec())
	);
	assert_eq!(
		full(table.resolve("!", b"t".to_vec())),
		Some(b"!t".to_vec())
	);
}

#[test]
fn t01_a_prefix_that_is_not_utf8_is_kept_as_bytes() {
	let mut table = TagTable::default();
	table.declare("!e!", b"x:\xff");
	assert_eq!(
		full(table.resolve("!e!", b"a".to_vec())),
		Some(b"x:\xffa".to_vec())
	);
}

#[test]
fn t02_an_empty_suffix_does_not_make_a_prefixed_tag_empty() {
	let mut table = TagTable::default();
	table.declare("!e!", b"x:");
	let tag = table
		.resolve("!e!", Vec::new())
		.expect("the handle is declared");
	assert!(!tag.is_empty());
	assert_eq!(tag.to_bytes(), b"x:".to_vec());
}

#[test]
fn t03_tags_with_different_splits_of_the_same_text_are_equal() {
	let mut table = TagTable::default();
	table.declare("!e!", b"x:");
	table.declare("!f!", b"x");
	let one = table.resolve("!e!", b"a".to_vec());
	let two = table.resolve("!f!", b":a".to_vec());
	assert_eq!(one, two);
	assert_eq!(full(one), Some(b"x:a".to_vec()));
}

#[test]
fn t04_the_empty_handle_with_an_empty_suffix_is_an_empty_tag() {
	let tag = TagTable::default()
		.resolve("", Vec::new())
		.expect("the empty handle always resolves");
	assert!(tag.is_empty());
	assert_eq!(tag.to_bytes(), Vec::<u8>::new());
}

#[test]
fn t05_an_empty_prefix_adds_nothing() {
	let mut table = TagTable::default();
	table.declare("!e!", b"");
	assert_eq!(
		full(table.resolve("!e!", b"x".to_vec())),
		Some(b"x".to_vec())
	);
}

#[test]
fn t06_a_tag_that_is_not_utf8_keeps_its_bytes_through_the_parser() {
	let tags = scalar_tags("!<%C0%AF> x\n");
	assert_eq!(tags.len(), 1);
	assert_eq!(tags[0].to_bytes(), vec![0xC0, 0xAF]);
}

#[test]
fn t07_an_escaped_prefix_is_kept_as_its_utf8_bytes() {
	let tags = scalar_tags("%TAG !e! %C3%A9:\n---\n!e!a 1\n");
	assert_eq!(tags.len(), 1);
	assert_eq!(tags[0].to_bytes(), "é:a".as_bytes().to_vec());
}

/// `clear` replaces the table, so that a document with many directives does not
/// leave a large allocation to every later document: no capacity is kept.
#[test]
fn t08_clearing_releases_the_capacity_of_the_table() {
	let mut table = TagTable::default();
	for n in 0..1_000 {
		assert!(table.declare(&format!("!h{n}!"), b"p"));
	}
	assert!(table.prefixes.capacity() >= 1_000);
	table.clear();
	assert_eq!(table.prefixes.capacity(), 0);
}

/// The local name of a tag, as an owned string, for comparisons.
fn local(tag: &Tag) -> Option<String> {
	tag.local_name()
}

#[test]
fn l01_a_local_tag_has_its_name_without_the_bang() {
	let tag = Tag::verbatim(b"!x");
	assert_eq!(tag.len(), 2);
	assert_eq!(local(&tag), Some("x".to_string()));
	assert_eq!(tag.local_name_len(), Some(1));
	assert!(!tag.is_empty());
}

#[test]
fn l02_a_lone_bang_is_its_own_local_name() {
	let tag = Tag::verbatim(b"!");
	assert_eq!(tag.len(), 1);
	assert_eq!(local(&tag), Some("!".to_string()));
	assert_eq!(tag.local_name_len(), Some(1));
}

#[test]
fn l03_a_global_tag_is_not_local() {
	let tag = Tag::verbatim(b"tag:yaml.org,2002:str");
	assert_eq!(tag.len(), 21);
	assert_eq!(local(&tag), None);
	assert_eq!(tag.local_name_len(), None);
}

#[test]
fn l04_a_local_tag_with_a_bang_inside_keeps_it() {
	let tag = Tag::verbatim(b"!!foo");
	assert_eq!(tag.len(), 5);
	assert_eq!(local(&tag), Some("!foo".to_string()));
	assert_eq!(tag.local_name_len(), Some(4));
}

#[test]
fn l05_an_empty_tag_is_not_local() {
	let tag = Tag::verbatim(b"");
	assert_eq!(tag.len(), 0);
	assert!(tag.is_empty());
	assert_eq!(local(&tag), None);
	assert_eq!(tag.local_name_len(), None);
}

#[test]
fn l06_a_local_tag_that_is_not_utf8_has_no_name() {
	let tag = Tag::verbatim(&[b'!', 0xC0, 0x80]);
	assert_eq!(tag.len(), 3);
	assert_eq!(local(&tag), None);
	assert_eq!(tag.local_name_len(), None);
}

#[test]
fn l07_a_prefixed_local_tag_counts_its_prefix_and_suffix() {
	let mut table = TagTable::default();
	assert!(table.declare("!e!", b"!x-"));
	let tag = table
		.resolve("!e!", b"y".to_vec())
		.expect("the handle is declared");
	assert_eq!(tag.len(), 4);
	assert_eq!(local(&tag), Some("x-y".to_string()));
	assert_eq!(tag.local_name_len(), Some(3));
}

#[test]
fn l08_is_matches_only_the_whole_text_across_the_boundary() {
	let mut table = TagTable::default();
	assert!(table.declare("!e!", b"x:"));
	let tag = table
		.resolve("!e!", b"a".to_vec())
		.expect("the handle is declared");
	assert!(tag.is(b"x:a"));
	assert!(!tag.is(b"x:"));
	assert!(!tag.is(b"x:ab"));
	assert!(!tag.is(b"x"));
	assert!(!tag.is(b":a"));
}

/// The escape `%C3` of the prefix is not a whole UTF-8 character, and the scanner
/// refuses the directive at that escape. The text and the place are the library's.
#[test]
fn t09_a_tag_prefix_escape_that_is_not_utf8_is_refused_by_the_scanner() {
	let input = "%TAG ! !%C3\n---\n!%A9 x\n";
	let mut scanner = crate::scanner::Scanner::new(input, Limits::default());
	let error = std::iter::from_fn(|| scanner.next_token().transpose())
		.find_map(Result::err)
		.expect("refused");
	assert_eq!(
		error.to_string(),
		"did not find URI escaped octet at line 1 column 12, while parsing a %TAG directive"
	);
	assert_eq!(
		error
			.location()
			.map(|at| (at.index(), at.line(), at.column())),
		Some((11, 1, 12))
	);
	let old = yaml_serde::from_str::<yaml_serde::Value>(input).expect_err("refused");
	assert_eq!(error.to_string(), old.to_string());
	assert_eq!(
		error
			.location()
			.map(|at| (at.index(), at.line(), at.column())),
		old.location()
			.map(|at| (at.index(), at.line(), at.column()))
	);
}

/// The local name of a tag is counted in bytes: `!é` is three bytes, and its name
/// `é` is two.
#[test]
fn l09_a_local_name_with_a_two_byte_character_is_counted_in_bytes() {
	let tag = Tag::verbatim("!é".as_bytes());
	assert_eq!(tag.len(), 3);
	assert_eq!(tag.local_name_len(), Some(2));
	assert_eq!(local(&tag), Some("é".to_string()));
}

/// The bytes judged as UTF-8 while `input` is read by value, on this thread.
fn judged_by(input: &str) -> usize {
	JUDGED.with(|judged| judged.set(0));
	crate::de::value_from_str(input, Limits::default()).expect("a value");
	JUDGED.with(std::cell::Cell::get)
}

/// A tag of 1 MiB that starts with `!` and ends in the escape `%C0%AF`, which
/// spells bytes that are not UTF-8. The scanner refuses an escape such as `%FF`
/// in a tag, so this is the nearest text it reads. Anchored once, the tag is
/// judged once, however many aliases replay it.
#[test]
fn g17_a_long_tag_is_judged_once_however_often_it_is_replayed() {
	let anchor = format!("- &x !<!{}%C0%AF> 1\n", "a".repeat(1 << 20));
	let once = judged_by(&format!("{anchor}- *x\n"));
	let many = judged_by(&format!("{anchor}{}", "- *x\n".repeat(500)));
	assert_eq!(many, once);
	assert!((1 << 20..2 << 20).contains(&once), "{once}");
}

/// A prefix of 1 MiB is judged once when it is declared, not once per node that
/// uses it: a thousand nodes cost the same judgement as one.
#[test]
fn g18_a_long_prefix_is_judged_once_for_a_thousand_nodes() {
	let head = format!("%TAG !e! {}\n---\n", "p".repeat(1 << 20));
	let one = judged_by(&format!("{head}!e!n 1\n"));
	let thousand = judged_by(&format!("{head}[{}]\n", "!e!n 1,".repeat(1_000)));
	assert!(one >= 1 << 20, "{one}");
	assert!(thousand.saturating_sub(one) < 1 << 20, "{one} {thousand}");
}

/// A prefix that is not UTF-8 makes the tag global for the name of a local tag,
/// whatever its suffix spells.
#[test]
fn h01_a_prefix_that_is_not_utf8_has_no_local_name() {
	let mut table = TagTable::default();
	assert!(table.declare("!e!", b"\xff"));
	let tag = table
		.resolve("!e!", b"a".to_vec())
		.expect("the handle is declared");
	assert_eq!(tag.local_name_len(), None);
	assert_eq!(local(&tag), None);
}

/// The defaults make `!t` a local tag whose name is `t`.
#[test]
fn h02_a_primary_handle_suffix_is_a_local_name_of_one_byte() {
	let mut table = TagTable::default();
	table.add_defaults();
	let tag = table
		.resolve("!", b"t".to_vec())
		.expect("the default handle");
	assert_eq!(full(Some(tag.clone())), Some(b"!t".to_vec()));
	assert_eq!(tag.len(), 2);
	assert_eq!(tag.local_name_len(), Some(1));
	assert_eq!(local(&tag), Some("t".to_string()));
}

/// A lone bang reached through a prefix keeps its bang as its name, so the name is
/// never empty.
#[test]
fn h03_a_lone_bang_through_a_prefix_is_its_own_name() {
	let mut table = TagTable::default();
	assert!(table.declare("!e!", b"!"));
	let tag = table
		.resolve("!e!", Vec::new())
		.expect("the handle is declared");
	assert_eq!(tag.local_name_len(), Some(1));
	assert_eq!(local(&tag), Some("!".to_string()));
}

/// The empty tag is the empty text, and the lone bang is not.
#[test]
fn h04_is_matches_the_empty_text_only_for_the_empty_tag() {
	assert!(Tag::verbatim(b"").is(b""));
	assert!(!Tag::verbatim(b"!").is(b""));
}

/// `is` compares bytes, so bytes that are not UTF-8 match as they are.
#[test]
fn h05_is_compares_bytes_that_are_not_utf8() {
	let tag = Tag::verbatim(&[0xC0, 0xAF]);
	assert!(tag.is(&[0xC0, 0xAF]));
	assert!(!tag.is(&[0xC0, 0xB0]));
}

/// A tag whose prefix is empty is its suffix, whatever the handle.
#[test]
fn h06_an_empty_prefix_leaves_the_suffix_as_the_whole_tag() {
	let mut table = TagTable::default();
	assert!(table.declare("!e!", b""));
	let tag = table
		.resolve("!e!", b"x".to_vec())
		.expect("the handle is declared");
	assert!(tag.is(b"x"));
	assert!(!tag.is(b""));
}

#[test]
fn h07_the_length_of_a_mebibyte_prefix_is_found_without_making_the_tag() {
	let mut table = TagTable::default();
	assert!(table.declare("!e!", &vec![b'p'; 1 << 20]));
	let tag = table
		.resolve("!e!", b"n".to_vec())
		.expect("the handle is declared");
	assert_eq!(tag.len(), (1 << 20) + 1);
	assert_eq!(tag.len(), tag.to_bytes().len());
}

#[test]
fn h08_a_mebibyte_of_bangs_is_a_local_name_of_its_length_found_without_a_copy() {
	let mut table = TagTable::default();
	assert!(table.declare("!e!", &vec![b'!'; 1 << 20]));
	let tag = table
		.resolve("!e!", b"a".to_vec())
		.expect("the handle is declared");
	assert_eq!(tag.local_name_len(), Some(1 << 20));
}

#[test]
fn h09_a_local_name_of_a_prefix_with_a_multibyte_character_is_counted_in_bytes() {
	let mut table = TagTable::default();
	assert!(table.declare("!e!", "!é:".as_bytes()));
	let tag = table
		.resolve("!e!", b"a".to_vec())
		.expect("the handle is declared");
	assert_eq!(local(&tag), Some("é:a".to_string()));
	assert_eq!(tag.local_name_len(), Some(4));
}

#[test]
fn h10_an_empty_suffix_gives_the_length_of_the_prefix() {
	let mut table = TagTable::default();
	assert!(table.declare("!e!", b"x:"));
	let tag = table
		.resolve("!e!", Vec::new())
		.expect("the handle is declared");
	assert_eq!(tag.len(), 2);
	assert_eq!(tag.len(), tag.to_bytes().len());
}
