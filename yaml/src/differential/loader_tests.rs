//! The loaded value against the library in use, over the corpus, and the
//! inputs on which the two are meant to differ.

use std::io::Write;
use std::path::PathBuf;

use yaml_serde::Value as OldValue;

use super::corpus::random_documents;
use super::events_corpus::{files, structured, PINNED};
use crate::de::value_with;
use crate::legacy::Legacy;
use crate::limits::Limits;
use crate::policy::{Policy, Shipped};

/// Inputs on which the reader is meant to differ from the library in use:
/// the identifier, the input, and the text the reader gives.
const CHANGED: &[(&str, &str, &str)] = &[
	(
		"redefined anchor",
		"a: &x 1\nb: &x 2\nc: &y 3\nd: *x\n",
		"ok Mapping {\"a\": Number(1), \"b\": Number(2), \"c\": Number(3), \"d\": Number(2)}",
	),
	(
		"control character position",
		"a: 1\nb: \u{1}\n",
		"err Some((8, 2, 4)) control characters are not allowed at line 2 column 4",
	),
	(
		"leading byte order mark",
		"\u{feff}name: x\nservices: {}\n",
		"ok Mapping {\"name\": String(\"x\"), \"services\": Mapping {}}",
	),
	(
		"BOM",
		"a: 1\n\u{feff}b: 2\n",
		"err Some((5, 2, 1)) a byte order mark is only allowed at the start of the file at line 2 column 1",
	),
	("core schema integers", "a: 0b101\n", "ok Mapping {\"a\": String(\"0b101\")}"),
];

/// The largest file of the external corpus that is read, in bytes.
const EXTERNAL_LIMIT: u64 = 64 * 1024;

/// The text of the library in use for `input`, with its place.
fn old(input: &str) -> String {
	match yaml_serde::from_str::<OldValue>(input) {
		Ok(value) => format!("ok {value:?}"),
		Err(error) => format!(
			"err {:?} {error}",
			error
				.location()
				.map(|at| (at.index(), at.line(), at.column()))
		),
	}
}

/// The text of the reader for `input` under policy `P`, with its place.
fn ours<P: Policy>(input: &str, limits: Limits) -> String {
	match value_with::<P>(input, limits) {
		Ok(value) => format!("ok {value:?}"),
		Err(error) => format!(
			"err {:?} {error}",
			error
				.location()
				.map(|at| (at.index(), at.line(), at.column()))
		),
	}
}

/// Assert that the reader under `P` reads `input` as the library in use does.
/// Values are compared as text, so the order of entries is compared too.
fn compare<P: Policy>(input: &str, limits: Limits) {
	assert_eq!(ours::<P>(input, limits), old(input), "input {input:.60?}");
}

/// Every readable file under the directory named by `PODUP_YAML_CORPUS`, up to
/// 64 KiB. Any other file is skipped, and the skip is written to stderr with its
/// reason. The walk keeps its own stack, so depth costs no call.
pub(super) fn external() -> Vec<String> {
	let Some(root) = std::env::var_os("PODUP_YAML_CORPUS") else {
		return Vec::new();
	};
	let mut stack: Vec<PathBuf> = vec![PathBuf::from(root)];
	let mut texts = Vec::new();
	let mut skipped = 0_usize;
	while let Some(dir) = stack.pop() {
		let Ok(entries) = std::fs::read_dir(&dir) else {
			skipped += 1;
			let _ = writeln!(
				std::io::stderr(),
				"skipped {dir:?}: not a readable directory"
			);
			continue;
		};
		for entry in entries.flatten() {
			let path = entry.path();
			let Ok(kind) = entry.file_type() else {
				skipped += 1;
				continue;
			};
			if kind.is_symlink() {
				skipped += 1;
				let _ = writeln!(std::io::stderr(), "skipped {path:?}: a symbolic link");
			} else if kind.is_dir() {
				stack.push(path);
			} else if entry.metadata().map(|meta| meta.len()).unwrap_or(u64::MAX) > EXTERNAL_LIMIT {
				skipped += 1;
				let _ = writeln!(std::io::stderr(), "skipped {path:?}: larger than 64 KiB");
			} else if let Ok(text) = std::fs::read_to_string(&path) {
				texts.push(text);
			} else {
				skipped += 1;
				let _ = writeln!(std::io::stderr(), "skipped {path:?}: not UTF-8");
			}
		}
	}
	let _ = writeln!(
		std::io::stderr(),
		"external corpus: read {}, skipped {skipped}",
		texts.len()
	);
	texts
}

#[test]
fn a_the_legacy_policy_reads_the_whole_corpus_as_the_old_library_does() {
	let repository = files();
	assert!(repository.len() >= 10, "{} files", repository.len());
	let mut inputs: Vec<String> = PINNED.iter().map(|input| (*input).to_owned()).collect();
	inputs.extend(repository);
	inputs.extend(structured(0x5eed_0005, 20_000));
	inputs.extend(random_documents(0x5eed_0006, 3_000));
	inputs.extend(external());
	// The generated part alone is 23,000 inputs; a shorter list means one stopped.
	assert!(inputs.len() >= 23_000 + PINNED.len(), "{}", inputs.len());
	for input in &inputs {
		compare::<Legacy>(input, Limits::default());
	}
}

#[test]
fn b_the_shipped_policy_reads_the_repository_corpus_as_the_old_library_does() {
	let repository = files();
	assert!(repository.len() >= 10, "{} files", repository.len());
	for input in PINNED
		.iter()
		.copied()
		.chain(repository.iter().map(String::as_str))
	{
		compare::<Shipped>(input, Limits::default());
	}
}

#[test]
fn b_the_changed_inputs_read_as_recorded_and_differ_from_the_old_library() {
	for (id, input, new) in CHANGED {
		assert_ne!(
			old(input),
			*new,
			"{id}: the old library gives the same text"
		);
		assert_eq!(
			ours::<Shipped>(input, Limits::default()),
			*new,
			"{id}: the reader"
		);
		compare::<Legacy>(input, Limits::default());
	}
}

/// Repository files that the compose limits refuse on purpose. Each is a seed
/// built to pass the flow ceiling, so under the compose limits it is refused
/// earlier: the path, the refusal under the compose limits, and the refusal
/// under the defaults.
const REFUSED_UNDER_COMPOSE: &[(&str, &str, &str)] = &[(
	"fuzz/seeds/parse_compose/deep-flow-nesting.yml",
	"flow nesting limit exceeded at line 4 column 113",
	"recursion limit exceeded at line 4 column 138",
)];

/// The message of the refusal of `input` under `limits`, or nothing when it is read.
fn refusal<P: Policy>(input: &str, limits: Limits) -> Option<String> {
	value_with::<P>(input, limits)
		.err()
		.map(|error| error.to_string())
}

#[test]
fn c_the_compose_limits_read_each_repository_file_as_the_defaults_do() {
	let repository = files();
	assert!(repository.len() >= 20, "{} files", repository.len());
	let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
	let mut exceptions = Vec::new();
	for (name, compose, defaults) in REFUSED_UNDER_COMPOSE {
		let text = std::fs::read_to_string(root.join(name))
			.unwrap_or_else(|error| panic!("{name}: {error}"));
		// A renamed seed is not compared any more, so its exception must not stay.
		assert!(repository.contains(&text), "{name} is not compared");
		exceptions.push((text, *compose, *defaults));
	}
	for input in &repository {
		match exceptions.iter().find(|(text, _, _)| text == input) {
			Some((_, compose, defaults)) => {
				assert_eq!(
					refusal::<Shipped>(input, Limits::compose()).as_deref(),
					Some(*compose),
					"under the compose limits"
				);
				assert_eq!(
					refusal::<Shipped>(input, Limits::default()).as_deref(),
					Some(*defaults),
					"under the defaults"
				);
			}
			None => assert_eq!(
				ours::<Shipped>(input, Limits::compose()),
				ours::<Shipped>(input, Limits::default()),
				"input {input:.60?}"
			),
		}
	}
}
