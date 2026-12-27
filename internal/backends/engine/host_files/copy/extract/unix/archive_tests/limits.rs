//! What one extraction may spend however many entries the archive holds.

use crate::error::ComposeError;

use super::super::super::hostile_support::{archive, dir, file, pax};
use super::super::limits::{Limits, MAX_PATH_COMPONENTS};
use super::super::{extract_limited, Directory};

fn sparse_entry(name: &str, size: u64) -> Vec<u8> {
	let mut header = tar::Header::new_gnu();
	header.set_path(name).unwrap();
	header.set_entry_type(tar::EntryType::GNUSparse);
	header.set_size(4);
	header.set_mode(0o644);
	let gnu = header.as_gnu_mut().unwrap();
	gnu.set_real_size(size);
	gnu.sparse[0].set_offset(size - 4);
	gnu.sparse[0].set_length(4);
	header.set_cksum();
	let mut bytes = header.as_bytes().to_vec();
	bytes.extend_from_slice(b"data");
	bytes.resize(512 + 512, 0);
	bytes
}

#[test]
fn an_archive_with_more_entries_than_the_limit_is_refused() {
	let tmp = tempfile::tempdir().unwrap();
	let root = Directory::open_host(tmp.path()).unwrap();
	let parts: Vec<Vec<u8>> = (0..5)
		.map(|i| file(&format!("f{i}"), b"x", 0o644))
		.collect();
	let limits = Limits {
		entries: 4,
		..Limits::default()
	};
	let err = extract_limited(&archive(&parts)[..], &root, limits)
		.err()
		.expect("a fifth entry must be refused");
	assert!(err.to_string().contains("too many entries"), "{err}");
	assert!(!tmp.path().join("f4").exists());
}

#[test]
fn an_archive_with_exactly_the_limit_of_entries_is_extracted() {
	let tmp = tempfile::tempdir().unwrap();
	let root = Directory::open_host(tmp.path()).unwrap();
	let parts: Vec<Vec<u8>> = (0..4)
		.map(|i| file(&format!("f{i}"), b"x", 0o644))
		.collect();
	let limits = Limits {
		entries: 4,
		..Limits::default()
	};
	if let Err(e) = extract_limited(&archive(&parts)[..], &root, limits) {
		panic!("four entries fit a limit of four: {e}");
	}
	assert!(tmp.path().join("f3").exists());
}

#[test]
fn sparse_entries_that_each_fit_but_together_exceed_the_total_are_refused() {
	let tmp = tempfile::tempdir().unwrap();
	let root = Directory::open_host(tmp.path()).unwrap();
	let parts = [
		sparse_entry("one", 600 * 1024),
		sparse_entry("two", 600 * 1024),
	];
	let limits = Limits {
		sparse_bytes: 1024 * 1024,
		..Limits::default()
	};
	let err = extract_limited(&archive(&parts)[..], &root, limits)
		.err()
		.expect("the second entry must be refused");
	assert!(err.to_string().contains("total limit"), "{err}");
}

/// Two sparse entries whose sizes add up to exactly the total limit are both
/// extracted: the limit refuses only what goes over it.
#[test]
fn sparse_entries_that_add_up_to_exactly_the_total_limit_are_extracted() {
	let tmp = tempfile::tempdir().unwrap();
	let root = Directory::open_host(tmp.path()).unwrap();
	let parts = [
		sparse_entry("one", 512 * 1024),
		sparse_entry("two", 512 * 1024),
	];
	let limits = Limits {
		sparse_bytes: 1024 * 1024,
		..Limits::default()
	};
	if let Err(e) = extract_limited(&archive(&parts)[..], &root, limits) {
		panic!("two sparse entries of 512 KiB fit a total of 1 MiB: {e}");
	}
	assert!(tmp.path().join("two").exists());
}

/// One byte less than the two sparse entries need refuses the second of them.
#[test]
fn sparse_entries_one_byte_over_the_total_limit_are_refused() {
	let tmp = tempfile::tempdir().unwrap();
	let root = Directory::open_host(tmp.path()).unwrap();
	let parts = [
		sparse_entry("one", 512 * 1024),
		sparse_entry("two", 512 * 1024),
	];
	let limits = Limits {
		sparse_bytes: 1024 * 1024 - 1,
		..Limits::default()
	};
	let err = extract_limited(&archive(&parts)[..], &root, limits)
		.err()
		.expect("the second entry must be refused");
	assert!(err.to_string().contains("total limit"), "{err}");
}

/// A directory met on the way to a file costs one entry, and its first header
/// gives that entry back. A second header for the same directory gives nothing
/// back, so the entry after it is over the limit.
#[test]
fn a_second_header_for_a_directory_gives_back_no_second_entry() {
	let tmp = tempfile::tempdir().unwrap();
	let root = Directory::open_host(tmp.path()).unwrap();
	let limits = Limits {
		entries: 3,
		..Limits::default()
	};
	let bytes = archive(&[
		file("d/f", b"x", 0o644),
		dir("d/", 0o755),
		dir("d/", 0o700),
		file("g", b"y", 0o644),
	]);
	let err = extract_limited(&bytes[..], &root, limits)
		.err()
		.expect("the fourth entry must be refused");
	assert!(err.to_string().contains("too many entries"), "{err}");
	assert!(!tmp.path().join("g").exists());
}

/// An archive whose one file sits `components` directories deep. The path is
/// a PAX record, since it is longer than a tar header holds.
fn deep_file_archive(components: usize) -> Vec<u8> {
	let path = format!("{}f", "x/".repeat(components - 1));
	archive(&[
		pax(&[("path", path.as_bytes())]),
		file("placeholder", b"x", 0o644),
	])
}

#[test]
fn directories_on_the_way_to_a_file_count_against_the_limit() {
	let tmp = tempfile::tempdir().unwrap();
	let root = Directory::open_host(tmp.path()).unwrap();
	let limits = Limits {
		entries: 2,
		..Limits::default()
	};
	let bytes = archive(&[file("a/b/c/d/e", b"x", 0o644)]);
	let err = extract_limited(&bytes[..], &root, limits)
		.err()
		.expect("four directories cost more than the one entry left");
	assert!(
		matches!(&err, ComposeError::Build(message) if message.as_str() == "cp: container archive holds too many entries"),
		"{err}"
	);
	assert!(!tmp.path().join("a/b/c/d/e").exists());
	assert!(
		!tmp.path().join("a/b").exists(),
		"a directory was created before its entry was paid for"
	);
}

#[test]
fn a_directory_header_after_its_children_costs_one_entry() {
	let tmp = tempfile::tempdir().unwrap();
	let root = Directory::open_host(tmp.path()).unwrap();
	let limits = Limits {
		entries: 3,
		..Limits::default()
	};
	let bytes = archive(&[
		file("d/f", b"x", 0o644),
		dir("d/", 0o755),
		file("g", b"y", 0o644),
	]);
	if let Err(e) = extract_limited(&bytes[..], &root, limits) {
		panic!("two headers and one directory met on the way fit a limit of three: {e}");
	}
	assert!(tmp.path().join("g").exists());
}

#[test]
fn directories_on_the_way_to_a_file_fit_when_the_limit_covers_them() {
	let tmp = tempfile::tempdir().unwrap();
	let root = Directory::open_host(tmp.path()).unwrap();
	let limits = Limits {
		entries: 5,
		..Limits::default()
	};
	let bytes = archive(&[file("a/b/c/d/e", b"x", 0o644)]);
	let result = extract_limited(&bytes[..], &root, limits);
	if let Err(e) = result {
		panic!("one header and four directories fit a limit of five: {e}");
	}
	assert!(tmp.path().join("a/b/c/d/e").exists());
}

#[test]
fn an_entry_path_with_more_components_than_the_limit_is_refused() {
	let tmp = tempfile::tempdir().unwrap();
	let root = Directory::open_host(tmp.path()).unwrap();
	let bytes = deep_file_archive(MAX_PATH_COMPONENTS + 1);
	let err = extract_limited(&bytes[..], &root, Limits::default())
		.err()
		.expect("a path one component past the limit must be refused");
	assert!(err.to_string().contains("components"), "{err}");
	assert!(!tmp.path().join("x").exists());
}

#[test]
fn an_entry_path_at_the_component_limit_is_extracted() {
	let tmp = tempfile::tempdir().unwrap();
	let root = Directory::open_host(tmp.path()).unwrap();
	let bytes = deep_file_archive(MAX_PATH_COMPONENTS);
	let result = extract_limited(&bytes[..], &root, Limits::default());
	if let Err(e) = result {
		panic!("a path of exactly the limit is accepted: {e}");
	}
	assert!(tmp.path().join("x").is_dir());
}

/// A sparse entry refused by the total limit leaves no file of its name behind.
#[test]
fn a_sparse_entry_refused_by_the_total_leaves_no_file_behind() {
	let tmp = tempfile::tempdir().unwrap();
	let root = Directory::open_host(tmp.path()).unwrap();
	let parts = [
		sparse_entry("one", 600 * 1024),
		sparse_entry("two", 600 * 1024),
	];
	let limits = Limits {
		sparse_bytes: 1024 * 1024,
		..Limits::default()
	};
	let err = extract_limited(&archive(&parts)[..], &root, limits)
		.err()
		.expect("the second entry must be refused");
	assert!(err.to_string().contains("total limit"), "{err}");
	assert!(
		!tmp.path().join("two").exists(),
		"the refused entry left a file"
	);
}

/// With no entry left in the budget, a file three directories deep is refused
/// before the first of its directories is made.
#[test]
fn a_file_over_the_entry_limit_makes_no_directory_on_the_way() {
	let tmp = tempfile::tempdir().unwrap();
	let root = Directory::open_host(tmp.path()).unwrap();
	let limits = Limits {
		entries: 1,
		..Limits::default()
	};
	let err = extract_limited(&archive(&[file("a/b/c", b"x", 0o644)])[..], &root, limits)
		.err()
		.expect("the file needs more entries than the limit");
	assert!(err.to_string().contains("too many entries"), "{err}");
	assert!(
		!tmp.path().join("a").exists(),
		"a directory was made before the refusal"
	);
}
