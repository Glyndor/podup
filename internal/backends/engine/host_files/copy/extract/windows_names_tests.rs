//! The Windows name rules, run on every platform through the `windows` flag.

use std::path::Path;

use super::{check_archive, NameCheck};

/// Check `names` in order on a host with the Windows rules and return the
/// first refusal.
fn first_refusal(names: &[&str]) -> Option<String> {
	let mut check = NameCheck::new(true);
	names
		.iter()
		.find_map(|name| check.check(Path::new(name)).err())
}

/// The refusal for one name, which must exist.
fn refusal(name: &str) -> String {
	first_refusal(&[name]).unwrap_or_else(|| panic!("{name:?} was accepted"))
}

#[test]
fn a_name_with_a_colon_is_refused_before_it_can_hide_a_stream() {
	let message = refusal("f.txt:notes");
	assert!(message.contains("f.txt:notes"), "{message}");
	assert!(message.contains("nothing hidden was written"), "{message}");
}

#[test]
fn every_character_windows_forbids_is_refused() {
	for name in [
		"a:b", "C:x", "C:\\x", "a<b", "a>b", "a\"b", "a|b", "a?b", "a*b",
	] {
		refusal(name);
	}
}

#[test]
fn a_backslash_inside_a_part_is_refused() {
	refusal("..\\..\\x");
	refusal("dir\\file");
}

#[test]
fn a_control_character_is_refused() {
	refusal("tab\there");
	refusal("bell\u{7}");
}

#[test]
fn reserved_device_names_are_refused_in_any_case_and_with_an_extension() {
	for name in [
		"CON",
		"prn",
		"Aux",
		"NUL",
		"com1",
		"COM9",
		"LPT0",
		"lpt9",
		"nul.txt",
		"con.tar.gz",
		"dir/NUL",
		"COM1.log",
	] {
		refusal(name);
	}
}

#[test]
fn a_part_ending_in_a_dot_or_a_space_is_refused() {
	refusal("trailing.");
	refusal("trailing ");
	refusal("dir /file");
	refusal("dir/file.");
}

#[test]
fn names_windows_can_hold_are_accepted() {
	let names = [
		"f.txt",
		"dir/sub/file.txt",
		"COM10",
		"CONSOLE",
		"a.b.c",
		"..",
		"./x",
		"/abs/ok",
		"d/",
		"d/",
	];
	assert_eq!(first_refusal(&names), None);
}

#[test]
fn a_name_that_differs_only_in_case_from_an_earlier_one_is_refused() {
	let message = first_refusal(&["One", "one"]).expect("refused");
	assert!(message.contains("\"one\""), "{message}");
	assert!(message.contains("\"One\""), "{message}");
	assert!(message.contains("ignores case"), "{message}");
}

#[test]
fn a_parent_folder_that_differs_only_in_case_is_refused() {
	assert!(first_refusal(&["One/a.txt", "one/b.txt"]).is_some());
	assert!(first_refusal(&["a/x", "A/x"]).is_some());
}

#[test]
fn the_same_spelling_twice_is_not_a_collision() {
	assert_eq!(first_refusal(&["f", "f"]), None);
	assert_eq!(first_refusal(&["d", "d/x", "d", "d/y"]), None);
}

#[test]
fn without_windows_rules_every_name_passes() {
	let mut check = NameCheck::new(false);
	for name in ["f.txt:notes", "One", "one", "CON", "a\\b"] {
		assert!(check.check(Path::new(name)).is_ok(), "{name}");
	}
}

/// One 512-byte header with the name written field by field, so names such as
/// `C:\x` survive, then the body padded to a block.
fn raw_entry(name: &str) -> Vec<u8> {
	let mut header = tar::Header::new_gnu();
	header.set_entry_type(tar::EntryType::Regular);
	header.set_mode(0o644);
	header.set_size(1);
	header.as_gnu_mut().expect("gnu").name[..name.len()].copy_from_slice(name.as_bytes());
	header.set_cksum();
	let mut out = header.as_bytes().to_vec();
	out.push(b'x');
	out.resize(out.len() + 511, 0);
	out
}

fn archive_of(names: &[&str]) -> Vec<u8> {
	let mut out: Vec<u8> = names.iter().flat_map(|n| raw_entry(n)).collect();
	out.resize(out.len() + 1024, 0);
	out
}

#[test]
fn an_archive_with_a_refused_name_fails_before_any_entry_is_written() {
	let bytes = archive_of(&["ok.txt", "f.txt:notes"]);
	let err = check_archive(&bytes[..], true).expect_err("refused");
	let text = err.to_string();
	assert!(text.contains("f.txt:notes"), "{text}");
	assert!(check_archive(&bytes[..], false).is_ok());
}

/// Reserved device names written with superscript digits are refused as the
/// plain ones are: Windows reserves `COM¹`, `COM²`, `COM³`, `LPT¹`, `LPT²`, `LPT³`.
#[test]
fn superscript_device_names_are_refused() {
	for name in ["COM\u{b9}", "com\u{b2}.log", "LPT\u{b3}", "lpt\u{b9}.txt"] {
		refusal(name);
	}
}
