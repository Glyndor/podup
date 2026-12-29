//! A path that `podup update` prints is shown in its plain form, never as the
//! `\\?\` verbatim form that `std::fs::canonicalize` returns on Windows.
//!
//! Every message of the update goes through `update::shown_text`, which strips
//! the prefix on text alone. A direct `fs::canonicalize` in `internal/update`
//! is allowed only where the long form is the value that is used, never shown,
//! and then it carries the comment below on the line before.

use std::fs;
use std::path::Path;

const ALLOWED_MARK: &str = "// long form: used to replace the file, never shown";

fn walk(dir: &Path, out: &mut Vec<String>) {
	for entry in fs::read_dir(dir).expect("read dir") {
		let path = entry.expect("dir entry").path();
		if path.is_dir() {
			walk(&path, out);
			continue;
		}
		if path.extension().map(|e| e == "rs") != Some(true) {
			continue;
		}
		let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
		if name.ends_with("tests.rs") {
			continue;
		}
		let src = fs::read_to_string(&path).expect("read source");
		let lines: Vec<&str> = src.lines().collect();
		for (i, line) in lines.iter().enumerate() {
			if !line.contains("fs::canonicalize(") {
				continue;
			}
			let marked = i > 0 && lines[i - 1].trim() == ALLOWED_MARK;
			if !marked {
				out.push(format!("{}:{}: `{}`", path.display(), i + 1, line.trim()));
			}
		}
	}
}

#[test]
fn update_shows_no_verbatim_path() {
	let mut found = Vec::new();
	walk(
		Path::new(env!("CARGO_MANIFEST_DIR"))
			.join("internal/update")
			.as_path(),
		&mut found,
	);
	assert!(
		found.is_empty(),
		"direct `fs::canonicalize` under internal/update; a shown path must go through \
		 `update::shown_text`, and a use that keeps the long form must carry on the line \
		 before the comment `{ALLOWED_MARK}`:\n  {}",
		found.join("\n  ")
	);
}
