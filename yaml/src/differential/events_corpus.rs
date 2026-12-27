//! The inputs of the event comparison: the positions pinned by hand, the YAML
//! files of the repository, and documents built from pieces that YAML gives
//! meaning to.

use std::path::{Path, PathBuf};

use super::corpus::Rng;

/// Inputs whose error place was pinned against the library in use.
pub(super) const PINNED: &[&str] = &[
	"a: 1\nb\nc: 2\n",
	"a: b: c\n",
	"a: - b\n",
	"a:\n\tb: 1\n",
	"a: |\n\tx\n",
	"a: @b\n",
	"a: `b\n",
	"a: \"b\n",
	"a: 'b\n",
	"a: [1, 2\n",
	"a: {b: 1\n",
	"a: {k:[x]}\n",
	"a: 1]\n",
	"a:\n  b: 1\n c: 2\n",
	"a: \"\\q\"\n",
	"a: \"\\ud800\"\n",
	"a: \"\\U00110000\"\n",
	"a: \"\\x1\"\n",
	"a: |0\n  x\n",
	"a: | x\n",
	"a: \"b\n---\nc\"\n",
	"a: *nope\n",
	"a: &x [*x]\n",
	"a: &x.y 1\n",
	"a: & 1\n",
	"a: !<x 1\n",
	"a: !h!x 1\n",
	"%FOO 1\n---\na: 1\n",
	"%YAML 2.0\n---\na: 1\n",
	"%YAML 1.2\n%YAML 1.2\n---\na: 1\n",
	"%TAG !a! x:\n%TAG !a! y:\n---\na: 1\n",
	"%YAML 1.1234567890\n---\na: 1\n",
	"%YAML 1.2\na: 1\n",
	"\"a\nb\": 1\n",
	"a: 1\n: 2\n",
	"a: 1\n---\nb: 2\n",
	"a: 1\n---\n[\n",
	"services:\n  web:\n    image: alpine\n    image: busybox\n",
	"1: a\n0x1: b\n",
	"a:\n  b: 18446744073709551616\n",
	"a: 1\na: 2\nb: [\n",
	"b: [1\na: 1\na: 2\n",
	"a: !!int x\n",
	"\u{e9}: \u{f1}: x\n",
	"a: 1\r\nb: c: d\r\n",
	"# x\n",
	"",
	"a: \"b\"#c\n",
	"a: {b:1}\n",
];

/// The directories of the repository whose YAML files are compared, from its root.
const DIRECTORIES: &[&str] = &[
	"bench/scenarios",
	"fuzz/seeds/parse_compose",
	"tests/fixtures",
];

/// The text of every `.yml` and `.yaml` file under `DIRECTORIES`. A file that is
/// not UTF-8 is skipped. The walk keeps its own stack, so depth costs no call.
pub(super) fn files() -> Vec<String> {
	let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
	let mut stack: Vec<PathBuf> = DIRECTORIES.iter().map(|dir| root.join(dir)).collect();
	let mut texts = Vec::new();
	while let Some(dir) = stack.pop() {
		let Ok(entries) = std::fs::read_dir(&dir) else {
			continue;
		};
		for entry in entries.flatten() {
			let path = entry.path();
			if path.is_dir() {
				stack.push(path);
			} else if matches!(
				path.extension().and_then(|ext| ext.to_str()),
				Some("yml" | "yaml")
			) {
				if let Ok(text) = std::fs::read_to_string(&path) {
					texts.push(text);
				}
			}
		}
	}
	texts
}

/// Documents of one to twelve pieces, where the pieces are the marks of YAML:
/// indicators, indentation, breaks, tags, directives, quotes and comments.
pub(super) fn structured(seed: u64, count: usize) -> Vec<String> {
	const PIECES: &[&str] = &[
		"a",
		"b",
		" ",
		"  ",
		"\n",
		"\n  ",
		"- ",
		": ",
		"? ",
		":",
		", ",
		"[",
		"]",
		"{",
		"}",
		"&x ",
		"*x",
		"!t ",
		"! ",
		"!!str ",
		"!e!s ",
		"---",
		"...",
		"%TAG !e! x:\n",
		"%YAML 1.1\n",
		"\"q\"",
		"'s'",
		"|\n",
		"# c",
		"\t",
	];
	let mut rng = Rng::new(seed);
	(0..count)
		.map(|_| {
			let pieces = 1 + rng.below(12);
			(0..pieces)
				.map(|_| PIECES[rng.below(PIECES.len())])
				.collect()
		})
		.collect()
}
