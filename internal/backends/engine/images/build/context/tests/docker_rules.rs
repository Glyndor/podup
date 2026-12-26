use super::*;

/// The regular files a build context packs under the ignore file `rules`,
/// where the tree holds `files` (context-relative paths) and the Dockerfile.
fn packed_files(rules: &str, files: &[&str]) -> Vec<String> {
	let dir = tempdir().unwrap();
	fs::write(dir.path().join("Dockerfile"), b"FROM alpine\n").unwrap();
	for file in files {
		let path = dir.path().join(file);
		fs::create_dir_all(path.parent().unwrap()).unwrap();
		fs::write(path, b"x").unwrap();
	}
	fs::write(dir.path().join(".dockerignore"), rules).unwrap();
	let bytes = build_context_tar(dir.path(), "Dockerfile", &[]).unwrap();
	tar_entries(&bytes)
		.into_iter()
		.filter(|(_, kind, _)| *kind == tar::EntryType::Regular)
		.map(|(name, _, _)| name)
		.collect()
}

/// One row of the table below: the rules, the files of the tree, the files the
/// build must leave out and the files it must keep.
type Rule = (
	&'static str,
	&'static [&'static str],
	&'static [&'static str],
	&'static [&'static str],
);

/// The rules Docker documents for `.dockerignore`, checked on the build path
/// with a real tree. Each row gives the rules, the files of the tree, the files
/// the build must leave out and the files it must keep.
#[test]
fn the_rules_docker_documents_hold_on_the_build_path() {
	let cases: &[Rule] = &[
		(
			"*.md\n!README*.md\nREADME-secret.md\n",
			&["README.md", "README-secret.md", "docs/guide.md"],
			&["README-secret.md"],
			&["README.md", "docs/guide.md"],
		),
		(
			"*/temp*\n",
			&[
				"somedir/temporary.txt",
				"somedir/subdir/temporary.txt",
				"temp.txt",
			],
			&["somedir/temporary.txt"],
			&["somedir/subdir/temporary.txt", "temp.txt"],
		),
		(
			"*/*/temp*\n",
			&["somedir/subdir/temporary.txt", "somedir/temporary.txt"],
			&["somedir/subdir/temporary.txt"],
			&["somedir/temporary.txt"],
		),
		(
			"temp?\n",
			&["tempa", "temp", "temporary.txt"],
			&["tempa"],
			&["temp", "temporary.txt"],
		),
		(
			"**/*.txt\n",
			&[
				"notes.txt",
				"app/requirements.txt",
				"app/deep/a.txt",
				"keep.md",
			],
			&["notes.txt", "app/requirements.txt", "app/deep/a.txt"],
			&["keep.md"],
		),
		(
			"secrets/\n!secrets/keep.json\n",
			&[
				"secrets/prod.json",
				"secrets/keep.json",
				"secrets/deep/keep.json",
			],
			&["secrets/prod.json", "secrets/deep/keep.json"],
			&["secrets/keep.json"],
		),
		(
			"secrets/\n!*.json\n",
			&["secrets/prod.json"],
			&["secrets/prod.json"],
			&[],
		),
		(
			"docs/**/*.draft\n",
			&["docs/a.draft", "docs/x/y/b.draft", "other/c.draft"],
			&["docs/a.draft", "docs/x/y/b.draft"],
			&["other/c.draft"],
		),
		(
			"*.log\n!keep.log\n",
			&["a.log", "keep.log", "sub/b.log"],
			&["a.log"],
			&["keep.log", "sub/b.log"],
		),
		(
			"**/node_modules\n",
			&["node_modules/x.js", "app/node_modules/y.js", "app/z.js"],
			&["node_modules/x.js", "app/node_modules/y.js"],
			&["app/z.js"],
		),
	];
	for (rules, files, excluded, kept) in cases {
		let packed = packed_files(rules, files);
		for path in excluded.iter() {
			assert!(
				!packed.iter().any(|p| p.as_str() == *path),
				"rules {rules:?} must leave out {path}: {packed:?}"
			);
		}
		for path in kept.iter() {
			assert!(
				packed.iter().any(|p| p.as_str() == *path),
				"rules {rules:?} must keep {path}: {packed:?}"
			);
		}
	}
}
