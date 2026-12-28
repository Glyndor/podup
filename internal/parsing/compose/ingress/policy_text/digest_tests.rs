//! The digests of the packs podup ships are the published ones. A published pack version keeps the digest of its rules,
//! every pack version folder under `ingress/packs` has a row here, and every pack digest the docs write is a row here.

use std::path::{Path, PathBuf};

use podup_ingress::packs;

/// Each published pack version, its name, its version and the digest of its rules.
const PUBLISHED: [(&str, &str, &str); 4] = [
	(
		"baseline",
		"1.0.0",
		"sha256:6e85cb6fb30d8800f13ab8f13cfe6a82525002b968536cbe4ef797d4d0d3436e",
	),
	(
		"nextjs",
		"1.0.0",
		"sha256:cbcb765b9309e3549ea83f1620e32ba2be2237c069093f41fcf6e9b768a0745e",
	),
	(
		"php",
		"1.0.0",
		"sha256:5c027c2e032433d0201f271f45c6804a1a53754779948f8280b8d5e5dd434c27",
	),
	(
		"php",
		"1.1.0",
		"sha256:012bc9762d3d93fd7972c69b6d6bc44d18a8e8021a76633926e84e4bb3ecd0f0",
	),
];

/// The message a changed published version, or a version without a row, gets.
const CHANGED: &str = "a published pack version does not change: add a new version";

/// The root of the source tree, where `ingress/packs` and `docs` are.
fn root() -> PathBuf {
	Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

/// The names of the directories inside `dir`, sorted.
fn dir_names(dir: &Path) -> Vec<String> {
	let entries =
		std::fs::read_dir(dir).unwrap_or_else(|error| panic!("{}: {error}", dir.display()));
	let mut names: Vec<String> = entries
		.map(|entry| entry.expect("a directory entry"))
		.filter(|entry| entry.path().is_dir())
		.map(|entry| entry.file_name().to_string_lossy().into_owned())
		.collect();
	names.sort();
	names
}

/// The pack version folders under `ingress/packs`, as (name, version) pairs.
fn version_folders() -> Vec<(String, String)> {
	let packs = root().join("ingress").join("packs");
	dir_names(&packs)
		.into_iter()
		.flat_map(|name| {
			let versions = dir_names(&packs.join(&name));
			versions
				.into_iter()
				.map(move |version| (name.clone(), version))
		})
		.collect()
}

/// The digests a text writes as `sha256:` and 64 hex digits. An image reference (`@sha256:`) and the all-zero digest
/// of a refused example are not pack digests, and are left out.
fn written_digests(text: &str) -> Vec<&str> {
	text.match_indices("sha256:")
		.filter_map(|(at, _)| {
			let hex = text.get(at + 7..at + 71)?;
			let is_hex = hex
				.bytes()
				.all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte));
			let is_image = text[..at].ends_with('@');
			let is_zero = hex.bytes().all(|byte| byte == b'0');
			(is_hex && !is_image && !is_zero).then(|| &text[at..at + 71])
		})
		.collect()
}

#[test]
fn every_published_pack_version_keeps_the_digest_of_its_rules() {
	for (name, version, digest) in PUBLISHED {
		let pack = packs::find(name, version)
			.unwrap_or_else(|| panic!("{name} {version} is not shipped: {CHANGED}"));
		let actual = super::digest_of(pack.rules);
		assert_eq!(
			actual, digest,
			"{name} {version} has digest {actual}, not {digest}: {CHANGED}"
		);
	}
}

#[test]
fn every_pack_version_folder_has_a_row() {
	let folders = version_folders();
	for (name, version) in &folders {
		assert!(
			PUBLISHED
				.iter()
				.any(|(row, row_version, _)| row == name && row_version == version),
			"the folder ingress/packs/{name}/{version} has no row in digest_tests.rs: {CHANGED}"
		);
	}
	for (name, version, _) in PUBLISHED {
		assert!(
			folders
				.iter()
				.any(|(folder, folder_version)| folder == name && folder_version == version),
			"the row {name} {version} has no folder under ingress/packs: {CHANGED}"
		);
	}
	for pack in packs::PACKS {
		assert!(
			PUBLISHED
				.iter()
				.any(|(row, row_version, _)| *row == pack.name && *row_version == pack.version),
			"{} {} ships without a row: {CHANGED}",
			pack.name,
			pack.version
		);
	}
}

#[test]
fn every_pack_digest_in_the_docs_is_a_published_one() {
	let docs = root().join("docs");
	let mut found = 0;
	for entry in
		std::fs::read_dir(&docs).unwrap_or_else(|error| panic!("{}: {error}", docs.display()))
	{
		let path = entry.expect("a directory entry").path();
		let is_page = path
			.file_name()
			.and_then(|name| name.to_str())
			.is_some_and(|name| name.starts_with("ingress") && name.ends_with(".md"));
		if !is_page {
			continue;
		}
		let text = std::fs::read_to_string(&path)
			.unwrap_or_else(|error| panic!("{}: {error}", path.display()));
		for digest in written_digests(&text) {
			found += 1;
			assert!(
				PUBLISHED.iter().any(|(_, _, row)| *row == digest),
				"{} writes {digest}, which is no published pack digest: {CHANGED}",
				path.display()
			);
		}
	}
	assert!(found > 0, "the docs write no pack digest to check");
}
