use super::*;

fn text(path: &Path<'_>) -> String {
	path.to_string()
}

#[test]
fn h1_the_root_is_a_dot() {
	assert_eq!(text(&Path::Root), ".");
}

#[test]
fn h2_an_item_of_the_root_sequence() {
	let root = Path::Root;
	assert_eq!(
		text(&Path::Seq {
			parent: &root,
			index: 0
		}),
		".[0]"
	);
}

/// Item 0 of the root sequence. A value that fails there is named by the same
/// path text the library in use gives, so the message is the library's.
#[test]
fn h9_item_zero_of_the_root_sequence_is_printed_as_the_library_prints_it() {
	let root = Path::Root;
	assert_eq!(
		text(&Path::Seq {
			parent: &root,
			index: 0
		}),
		".[0]"
	);
	let input = "- !!int x\n";
	let ours =
		crate::de::value_from_str(input, crate::limits::Limits::default()).expect_err("refused");
	let old = yaml_serde::from_str::<yaml_serde::Value>(input).expect_err("refused");
	assert_eq!(ours.to_string(), old.to_string());
	assert!(ours.to_string().starts_with(".[0]: "));
}

#[test]
fn h3_a_key_under_the_root() {
	let root = Path::Root;
	assert_eq!(
		text(&Path::Map {
			parent: &root,
			key: "a"
		}),
		"a"
	);
}

#[test]
fn h4_a_key_under_a_key_is_dotted() {
	let root = Path::Root;
	let a = Path::Map {
		parent: &root,
		key: "a",
	};
	assert_eq!(
		text(&Path::Map {
			parent: &a,
			key: "b"
		}),
		"a.b"
	);
}

#[test]
fn h5_an_item_under_a_key_has_no_dot() {
	let root = Path::Root;
	let a = Path::Map {
		parent: &root,
		key: "a",
	};
	assert_eq!(
		text(&Path::Seq {
			parent: &a,
			index: 1
		}),
		"a[1]"
	);
}

#[test]
fn h6_an_unknown_key_is_a_question_mark() {
	let root = Path::Root;
	let a = Path::Map {
		parent: &root,
		key: "a",
	};
	assert_eq!(text(&Path::Unknown { parent: &root }), "?");
	assert_eq!(text(&Path::Unknown { parent: &a }), "a.?");
}

#[test]
fn h7_an_alias_prints_the_path_it_is_at() {
	let root = Path::Root;
	let a = Path::Map {
		parent: &root,
		key: "a",
	};
	assert_eq!(text(&Path::Alias { parent: &a }), "a");
	assert_eq!(text(&Path::Alias { parent: &root }), ".");
}

#[test]
fn h8_a_key_under_an_alias_of_the_root_keeps_both_dots() {
	let root = Path::Root;
	let alias = Path::Alias { parent: &root };
	assert_eq!(
		text(&Path::Map {
			parent: &alias,
			key: "k"
		}),
		"..k"
	);
}
