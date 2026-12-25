use super::corpus::{random_documents, random_scalars};
use super::*;

/// The byte offset a library message names: its `at position N` suffix, or 0
/// when the message has none.
fn offset_of(message: &str) -> usize {
	message
		.rsplit_once(" at position ")
		.and_then(|(_, number)| number.parse().ok())
		.unwrap_or(0)
}

/// The text without a leading sign.
fn unsigned(text: &str) -> &str {
	text.strip_prefix(['+', '-']).unwrap_or(text)
}

/// The text is a sign and then `prefix`.
fn signed_with(text: &str, prefix: &str) -> bool {
	text.strip_prefix(['+', '-'])
		.is_some_and(|rest| rest.starts_with(prefix))
}

#[test]
fn random_documents_are_refused_where_the_library_refuses_them() {
	let mut refused = 0;
	for doc in random_documents(0x5eed_0001, 3_000) {
		let has_refused = doc.chars().any(|c| !is_printable(c));
		let ours = read_all::<Legacy>(&doc).err().map(|e| e.to_string());
		let shipped = read_all::<Shipped>(&doc).err();
		if !has_refused {
			assert_eq!(ours, None, "{doc:?}");
			assert!(shipped.is_none(), "{doc:?}");
			continue;
		}
		let theirs = yaml_serde::from_str::<Value>(&doc)
			.err()
			.map(|e| e.to_string())
			.expect("the library refuses a document with a refused character");
		assert!(
			theirs.starts_with("control characters are not allowed"),
			"{doc:?}: {theirs}"
		);
		assert_eq!(ours.as_deref(), Some(theirs.as_str()), "{doc:?}");
		let shipped = shipped.expect("the shipped reader refuses it too");
		let location = shipped.location().expect("location");
		assert_eq!(location.index(), offset_of(&theirs), "{doc:?}");
		refused += 1;
	}
	assert!(refused > 500, "only {refused} documents were refused");
}

#[test]
fn random_scalars_are_typed_by_legacy_as_the_library_types_them() {
	let mut typed = 0;
	for text in random_scalars(0x5eed_0003, 4_000) {
		let theirs = old_kind(&text);
		if theirs.starts_with("err") {
			continue;
		}
		assert_eq!(kind_of(plain_with::<Legacy>(&text)), theirs, "{text:?}");
		typed += 1;
	}
	assert!(typed > 1_000, "only {typed} scalars were typed");
}

#[test]
fn every_scalar_retyped_by_the_shipped_reader_is_a_named_class() {
	let corpus = SCALARS
		.iter()
		.map(|text| text.to_string())
		.chain(random_scalars(0x5eed_0004, 4_000));
	for text in corpus {
		let legacy = kind_of(plain_with::<Legacy>(&text));
		let shipped = kind_of(plain_with::<Shipped>(&text));
		if legacy == shipped {
			continue;
		}
		let binary = unsigned(&text).starts_with("0b");
		let signed_hex = signed_with(&text, "0x");
		let signed_octal = signed_with(&text, "0o");
		assert!(
			binary || signed_hex || signed_octal,
			"{text:?}: legacy {legacy}, shipped {shipped}"
		);
	}
}
