//! The typed reads of the two libraries over the corpus: the same document read
//! into a compose-shaped structure, the same structure read from its untyped
//! value, and the same structure written back as a value.

use std::collections::BTreeMap;
use std::fmt::Debug;

use yaml_serde::Value as Old;

use super::corpus::{random_documents, Rng};
use super::events_corpus::{files, structured, PINNED};
use super::loader_tests::external;
use super::typed_models::File;
use crate::de::node_with;
use crate::legacy::Legacy;
use crate::limits::Limits;
use crate::policy::{Policy, Shipped};
use crate::value::Value as Ours;

/// Documents of compose files, each with one of the shapes the structure reads:
/// every service field with a value it accepts and one it refuses, the YAML
/// features that give a value its meaning (anchors, merge keys, tags), a second
/// document, duplicate keys and syntax errors. No document defines an anchor
/// twice, uses a `0b` spelling or a byte order mark, so the reader and the
/// library in use agree on every one of them.
const COMPOSE: &[&str] = &[
	"services:\n  web:\n    image: alpine:3\n",
	"services:\n  web:\n    image: 5\n",
	"services:\n  web:\n    command: echo hi\n",
	"services:\n  web:\n    command: [echo, hi]\n",
	"services:\n  web:\n    command: {a: 1}\n",
	"services:\n  web:\n    environment:\n      A: 1\n      B: ~\n      C: x\n",
	"services:\n  web:\n    environment:\n      - A=1\n      - B\n",
	"services:\n  web:\n    environment: 5\n",
	"services:\n  web:\n    ports:\n      - \"8080:80\"\n      - target: 80\n        published: \"8080\"\n",
	"services:\n  web:\n    ports:\n      - target: x\n",
	"services:\n  web:\n    ports:\n      - 8080\n",
	"services:\n  web:\n    mode: 0o644\n",
	"services:\n  web:\n    mode: 0700\n",
	"services:\n  web:\n    mode: 8\n",
	"services:\n  web:\n    mode: 0o8\n",
	"services:\n  web:\n    mode: x\n",
	"services:\n  web:\n    mode: true\n",
	"services:\n  web:\n    deploy:\n      replicas: 3\n      pids: -1\n",
	"services:\n  web:\n    deploy:\n      replicas: -3\n",
	"services:\n  web:\n    privileged: true\n",
	"services:\n  web:\n    privileged: yes\n",
	"services:\n  web:\n    privileged: maybe\n",
	"services:\n  web:\n    cpus: 1.5\n",
	"services:\n  web:\n    cpus: 2\n",
	"services:\n  web:\n    cpus: x\n",
	"services:\n  web:\n    restart: always\n",
	"services:\n  web:\n    restart: on_failure\n",
	"services:\n  web:\n    restart: sometimes\n",
	"services:\n  web:\n    healthcheck:\n      test: [CMD, curl, -f, http://x]\n      retries: 3\n      disable: false\n",
	"services:\n  web:\n    healthcheck:\n      interval: 5s\n",
	"services:\n  web:\n    umask: 022\n",
	"services:\n  web:\n    umask: 18\n",
	"services:\n  web:\n    umask: ~\n",
	"services:\n  web:\n    labels:\n      a: b\n      c: \"d\"\n",
	"services:\n  web:\n    labels:\n      a: 1\n",
	"x-common: &c\n  restart: always\nservices:\n  web:\n    <<: *c\n    image: alpine\n",
	"services:\n  web:\n    environment: !reset\n",
	"services:\n  web:\n    environment: !override\n      A: 1\n",
	"x-tagged: !custom {a: 1}\nservices: {}\n",
	"x-anchor: &a 1\nservices:\n  web:\n    cpus: *a\n",
	"services:\n  web:\n    image: a\n---\nservices:\n  db:\n    image: b\n",
	"services:\n  web:\n    image: a\n    image: b\n",
	"services:\n  web: [\n    image: x\n",
	"services:\n  web:\n    privileged: notabool\n  db: [\n",
	"services:\n  web:\n    image: alpine\n    unknown_key: 1\n    x-note: {a: b}\n",
	"version: '3.9'\nname: app\ninclude:\n  - other.yml\nvolumes:\n  data:\n    driver: local\n  ext:\n    external: true\n  empty:\n",
	"volumes:\n  v:\n    driver: 5\n",
	"volumes: []\n",
	"services: []\n",
	"",
	"# only a comment\n",
	"services:\n  web:\n    image: alpine\n    ports: []\n    labels: {}\n    environment: {}\n    command: []\n",
	"services:\n  web:\n    command: [\"sh\", \"-c\", \"x\"]\n",
	"services:\n  web:\n    healthcheck: ~\n",
	"services:\n  web:\n    deploy: ~\n    restart: ~\n",
	"services:\n  web: ~\n",
	"services:\n  web:\n    image: &i alpine\n  db:\n    image: *i\n",
	"services:\n  web:\n    image: *missing\n",
	"services:\n  web:\n    image: !!str 5\n",
	"services:\n  web:\n    cpus: !!float 1\n",
];

/// Service fields with random values, under one service named `web`: one to
/// eight lines, each a field name and a value that YAML reads in different ways.
fn composed(seed: u64, count: usize) -> Vec<String> {
	const FIELDS: &[&str] = &[
		"image",
		"command",
		"environment",
		"ports",
		"mode",
		"deploy",
		"privileged",
		"cpus",
		"restart",
		"healthcheck",
		"umask",
		"labels",
	];
	const VALUES: &[&str] = &[
		"1", "-1", "0x1A", "0755", "1.5", "true", "yes", "~", "x", "\"5\"", "[]", "[a]", "{}",
		"{a: 1}", "!reset x", "*a", "&a x",
	];
	let mut rng = Rng::new(seed);
	(0..count)
		.map(|_| {
			let mut text = String::from("services:\n  web:\n");
			for _ in 0..1 + rng.below(8) {
				let field = FIELDS[rng.below(FIELDS.len())];
				let value = VALUES[rng.below(VALUES.len())];
				text.push_str(&format!("    {field}: {value}\n"));
			}
			text
		})
		.collect()
}

/// The text of an outcome of the library in use: the value, or the message and
/// the place of the error.
fn old_render<T: Debug>(result: &Result<T, yaml_serde::Error>) -> String {
	match result {
		Ok(value) => format!("ok {value:?}"),
		Err(error) => format!(
			"err {:?} {error}",
			error
				.location()
				.map(|at| (at.index(), at.line(), at.column()))
		),
	}
}

/// The text of an outcome of the reader: the value, or the message and the place
/// of the error.
fn our_render<T: Debug>(result: &Result<T, crate::error::Error>) -> String {
	match result {
		Ok(value) => format!("ok {value:?}"),
		Err(error) => format!(
			"err {:?} {error}",
			error
				.location()
				.map(|at| (at.index(), at.line(), at.column()))
		),
	}
}

/// The four comparisons of one input under `P`.
fn compare<P: Policy>(input: &str) {
	let text = |what: &str| format!("{what} of {input:.60?}");

	// The text: the input read into the structure.
	let old_file = yaml_serde::from_str::<File<Old>>(input);
	let our_file = node_with::<P, File<Ours>>(input, Limits::default());
	assert_eq!(
		our_render(&our_file),
		old_render(&old_file),
		"{}",
		text("text")
	);

	// The value: the input read as a value, then the value read into the structure.
	let old_value = yaml_serde::from_str::<Old>(input);
	if let Ok(old_inner) = &old_value {
		let our_value = node_with::<P, Ours>(input, Limits::default());
		assert_eq!(
			our_render(&our_value),
			old_render(&old_value),
			"{}",
			text("value")
		);
		if let Ok(our_value) = our_value {
			let old_typed = yaml_serde::from_value::<File<Old>>(old_inner.clone());
			let our_typed = crate::de::value::from_value::<File<Ours>>(our_value);
			assert_eq!(
				our_render(&our_typed),
				old_render(&old_typed),
				"{}",
				text("from value")
			);
		}
	}

	// The written structure: the structure from the text, written back as a value.
	if let (Ok(old_file), Ok(our_file)) = (&old_file, &our_file) {
		assert_eq!(
			our_render(&crate::ser::to_value(our_file)),
			old_render(&yaml_serde::to_value(old_file)),
			"{}",
			text("written")
		);
	}

	// The maps: the input as a sequence of maps of values.
	let old_maps = yaml_serde::from_str::<Vec<BTreeMap<String, Old>>>(input);
	let our_maps = node_with::<P, Vec<BTreeMap<String, Ours>>>(input, Limits::default());
	assert_eq!(
		our_render(&our_maps),
		old_render(&old_maps),
		"{}",
		text("maps")
	);
}

#[test]
fn typed_reads_match_on_the_written_corpus() {
	let repository = files();
	assert!(repository.len() >= 10, "{} files", repository.len());
	let inputs = PINNED
		.iter()
		.map(|input| (*input).to_owned())
		.chain(repository)
		.chain(COMPOSE.iter().map(|input| (*input).to_owned()));
	for input in inputs {
		compare::<Shipped>(&input);
	}
}

#[test]
fn typed_reads_match_on_the_generated_corpus() {
	let mut inputs = structured(0x5eed_0007, 20_000);
	inputs.extend(random_documents(0x5eed_0008, 3_000));
	inputs.extend(external());
	inputs.extend(composed(0x5eed_0009, 5_000));
	for input in &inputs {
		compare::<Legacy>(input);
	}
}

#[test]
fn the_corpus_reaches_both_outcomes() {
	let mut inputs: Vec<String> = COMPOSE.iter().map(|input| (*input).to_owned()).collect();
	inputs.extend(structured(0x5eed_0007, 20_000));
	inputs.extend(random_documents(0x5eed_0008, 3_000));
	inputs.extend(composed(0x5eed_0009, 5_000));
	let (mut read, mut refused) = (0_usize, 0_usize);
	for input in &inputs {
		if yaml_serde::from_str::<File<Old>>(input).is_ok() {
			read += 1;
		} else {
			refused += 1;
		}
	}
	assert!(read >= 30, "{read} inputs read as a structure");
	assert!(refused >= 30, "{refused} inputs refused as a structure");
}

#[test]
fn a_listed_difference_is_seen() {
	// The old typed integer read accepts the `0b` spelling; the reader keeps it as
	// text, which an integer field refuses (a binary or signed hexadecimal spelling).
	let input = "services:\n  web:\n    deploy: {pids: 0b1}\n";
	let old = yaml_serde::from_str::<File<Old>>(input);
	let ours = node_with::<Shipped, File<Ours>>(input, Limits::default());
	assert!(old.is_ok(), "{}", old_render(&old));
	assert!(ours.is_err(), "{}", our_render(&ours));
	assert_ne!(old_render(&old), our_render(&ours));
}

#[test]
fn a_mode_with_no_octal_digits_is_refused_and_a_null_mode_is_none() {
	let input = "services:\n  web:\n    mode: 0o\n";
	let error = node_with::<Shipped, File<Ours>>(input, Limits::default()).expect_err("refused");
	assert!(
		error
			.to_string()
			.contains("invalid mode \"0o\": cannot parse integer from empty string"),
		"{error}"
	);
	let input = "services:\n  web:\n    mode: ~\n";
	let file = node_with::<Shipped, File<Ours>>(input, Limits::default()).expect("a null mode");
	assert!(format!("{file:?}").contains("mode: None"), "{file:?}");
}
