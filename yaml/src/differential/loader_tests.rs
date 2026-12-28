use std::io::Write;
use std::path::PathBuf;

use yaml_serde::Value as OldValue;

use super::corpus::{random_documents, seed, seed_from, SeedReport, Tally};
use super::events_corpus::{files, structured, PINNED};
use super::triggers::{has_trigger, in_domain, judge, Judgement};
use crate::de::value_with;
use crate::error::{Error, Mark};
use crate::legacy::Legacy;
use crate::limits::Limits;
use crate::policy::{Policy, Shipped};
use crate::resolve::Integer;

/// One row of the expected-change table: its identifier, the input, and the
/// outcome of the library in use and of the reader, as text.
struct Row {
	id: String,
	input: String,
	old: String,
	new: String,
}

/// The rows of `yaml/tests/fixtures/expected_changes.golden`: identifier, input
/// and both outcomes, separated by tabs. The input is written with `\n`, `\r`,
/// `\t`, `\\` and `\u{...}` escapes.
fn expected_changes() -> Vec<Row> {
	include_str!("../../tests/fixtures/expected_changes.golden")
		.lines()
		.filter(|line| !line.is_empty() && !line.starts_with('#'))
		.map(|line| {
			let fields: Vec<&str> = line.split('\t').collect();
			assert_eq!(fields.len(), 4, "row {line:?}");
			Row {
				id: fields[0].to_owned(),
				input: unescape(fields[1]),
				old: fields[2].to_owned(),
				new: fields[3].to_owned(),
			}
		})
		.collect()
}

fn unescape(text: &str) -> String {
	let mut out = String::new();
	let mut chars = text.chars();
	while let Some(c) = chars.next() {
		if c != '\\' {
			out.push(c);
			continue;
		}
		match chars.next() {
			Some('n') => out.push('\n'),
			Some('r') => out.push('\r'),
			Some('t') => out.push('\t'),
			Some('\\') => out.push('\\'),
			Some('u') => {
				let hex: String = chars
					.by_ref()
					.skip_while(|c| *c != '{')
					.skip(1)
					.take_while(|c| *c != '}')
					.collect();
				let code = u32::from_str_radix(&hex, 16).expect("a hexadecimal code point");
				out.push(char::from_u32(code).expect("a code point"));
			}
			other => panic!("no escape for {other:?}"),
		}
	}
	out
}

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

/// Comparison A: every input in the domain is read by `P` as the library in use
/// reads it. Values are compared as text, so the order of entries is compared too.
fn check_a<P: Policy>(inputs: &[String]) -> Result<Tally, String> {
	let mut tally = Tally::default();
	for input in inputs {
		if !in_domain(input) {
			tally.out_of_domain += 1;
			continue;
		}
		tally.compared += 1;
		let (ours, theirs) = (ours::<P>(input, Limits::default()), old(input));
		if ours != theirs {
			return Err(format!(
				"input {input:.60?}: reader {ours}, library {theirs}"
			));
		}
	}
	Ok(tally)
}

/// Comparison B: `P` against the library in use on the committed inputs and on the
/// generated ones. A difference must be a row of `rows` with the same input and the
/// same two outcomes, and every row must differ. A generated input with a trigger
/// is left out; a committed one is always compared.
fn check_b<P: Policy>(
	committed: &[String],
	generated: &[String],
	rows: &[Row],
) -> Result<Tally, String> {
	let mut tally = Tally::default();
	let mut differs = vec![false; rows.len()];
	let candidates = committed
		.iter()
		.map(|input| (input, false))
		.chain(generated.iter().map(|input| (input, true)));
	for (input, is_generated) in candidates {
		if !in_domain(input) {
			tally.out_of_domain += 1;
			continue;
		}
		if is_generated && has_trigger(input) {
			tally.with_trigger += 1;
			continue;
		}
		tally.compared += 1;
		let (ours, theirs) = (ours::<P>(input, Limits::default()), old(input));
		if ours == theirs {
			continue;
		}
		match rows
			.iter()
			.position(|row| row.input == *input && row.old == theirs && row.new == ours)
		{
			Some(index) => differs[index] = true,
			None => {
				return Err(format!(
					"unlisted difference on {input:.60?}: reader {ours}, library {theirs}"
				));
			}
		}
	}
	if let Some(index) = differs.iter().position(|seen| !seen) {
		return Err(format!(
			"row {} does not differ on {:?}",
			rows[index].id, rows[index].input
		));
	}
	Ok(tally)
}

/// The fewest documents each comparison must compare, a tenth of what the default
/// seed gives (A 23,071, B 20,729, C 4,896), so that a domain or trigger rule that
/// leaves nearly everything out fails.
const FLOOR_A: usize = 2_300;
const FLOOR_B: usize = 2_000;
const FLOOR_C: usize = 480;

/// Fails when a comparison compared fewer documents than `floor`.
fn at_least(tally: &Tally, floor: usize, name: &str) -> Result<(), String> {
	if tally.compared < floor {
		return Err(format!(
			"{name} compared {} documents, fewer than {floor}",
			tally.compared
		));
	}
	Ok(())
}

/// The shipped policy, except that `12` reads as 13: a wrong typing of one spelling.
struct Wrong;

impl Policy for Wrong {
	fn check_characters(rest: &str, at: Mark) -> Result<(Mark, usize), Error> {
		Shipped::check_characters(rest, at)
	}

	fn integer(text: &str) -> Option<Integer> {
		if text == "12" {
			Some(Integer::Unsigned(13))
		} else {
			Shipped::integer(text)
		}
	}

	fn byte_order_mark(at: Mark) -> Result<usize, Error> {
		Shipped::byte_order_mark(at)
	}

	fn anchor_id(names: usize, definitions: usize) -> usize {
		Shipped::anchor_id(names, definitions)
	}
}

#[test]
fn a_wrong_typing_of_one_spelling_fails_a_b_and_c() {
	let inputs = ["a: 12\n".to_owned()];
	assert!(
		check_a::<Wrong>(&inputs).is_err(),
		"A accepted a wrong policy"
	);
	assert!(
		check_b::<Wrong>(&inputs, &[], &expected_changes()).is_err(),
		"B accepted a wrong policy"
	);
	let (ours, theirs) = (
		ours::<Wrong>(&inputs[0], Limits::default()),
		old(&inputs[0]),
	);
	assert!(
		matches!(judge(&inputs[0], &ours, &theirs), Judgement::Differ(_)),
		"C accepted {ours} for {theirs}"
	);
}

#[test]
fn c_the_verdict_of_a_trigger_is_left_out_and_never_agreement() {
	assert_eq!(judge("a: 0b1\n", "same", "same"), Judgement::LeftOut);
	assert_eq!(judge("a: 1\n", "same", "same"), Judgement::Agree);
	assert!(matches!(judge("a: 1\n", "x", "y"), Judgement::Differ(_)));
}

#[test]
fn a_the_legacy_policy_reads_the_whole_corpus_as_the_old_library_does() {
	let repository = files();
	assert!(repository.len() >= 10, "{} files", repository.len());
	let seed_value = seed(0x5eed_0005);
	let _report = SeedReport(seed_value);
	let mut inputs: Vec<String> = PINNED.iter().map(|input| (*input).to_owned()).collect();
	inputs.extend(repository);
	inputs.extend(structured(seed_value, 20_000));
	inputs.extend(random_documents(seed_value.wrapping_add(1), 3_000));
	inputs.extend(external());
	// The generated part alone is 23,000 inputs; a shorter list means one stopped.
	assert!(inputs.len() >= 23_000 + PINNED.len(), "{}", inputs.len());
	let tally = check_a::<Legacy>(&inputs).unwrap_or_else(|why| panic!("{why}"));
	at_least(&tally, FLOOR_A, "A").unwrap_or_else(|why| panic!("{why}"));
	tally.report("A");
}

#[test]
fn b_the_shipped_policy_differs_from_the_library_only_in_the_listed_rows() {
	let rows = expected_changes();
	let repository = files();
	assert!(repository.len() >= 10, "{} files", repository.len());
	let mut committed: Vec<String> = PINNED.iter().map(|input| (*input).to_owned()).collect();
	committed.extend(repository);
	committed.extend(rows.iter().map(|row| row.input.clone()));
	let seed_value = seed(0x5eed_0005);
	let _report = SeedReport(seed_value);
	let mut generated = structured(seed_value, 20_000);
	generated.extend(random_documents(seed_value.wrapping_add(1), 3_000));
	let tally =
		check_b::<Shipped>(&committed, &generated, &rows).unwrap_or_else(|why| panic!("{why}"));
	at_least(&tally, FLOOR_B, "B").unwrap_or_else(|why| panic!("{why}"));
	tally.report("B");
}

#[test]
fn c_the_judgement_of_the_generated_documents_finds_no_difference() {
	let seed_value = seed(0x5eed_0005);
	let _report = SeedReport(seed_value);
	let mut tally = Tally::default();
	for input in structured(seed_value, 5_000) {
		if !in_domain(&input) {
			tally.out_of_domain += 1;
			continue;
		}
		let (ours, theirs) = (ours::<Shipped>(&input, Limits::default()), old(&input));
		match judge(&input, &ours, &theirs) {
			Judgement::LeftOut => tally.with_trigger += 1,
			Judgement::Agree => tally.compared += 1,
			Judgement::Differ(why) => panic!("{why}"),
		}
	}
	at_least(&tally, FLOOR_C, "C").unwrap_or_else(|why| panic!("{why}"));
	tally.report("C");
}

/// The largest file of the external corpus that is read, in bytes.
const EXTERNAL_LIMIT: u64 = 64 * 1024;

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

#[test]
fn the_domain_takes_exactly_the_size_and_depth_limits() {
	assert!(in_domain(&"a".repeat(65_536)));
	assert!(!in_domain(&"a".repeat(65_537)));
	assert!(in_domain(&format!(
		"{}{}",
		"[".repeat(100),
		"]".repeat(100)
	)));
	assert!(!in_domain(&"[".repeat(101)));
}

#[test]
fn a_closing_bracket_inside_quotes_does_not_lower_the_depth() {
	assert!(!in_domain(&r#"["]",["#.repeat(200)));
}

#[test]
fn has_trigger_names_each_construct() {
	assert!(!has_trigger("a: &x 1\n"));
	assert!(has_trigger("a: &x 1\nb: &x 2\n"));
	assert!(has_trigger("a: &x [1]\nb: *x\nc: &x 2\n"));
	assert!(!has_trigger("a: &x 1\nb: &y 2\n"));
	for text in ["a: 0b1\n", "a: 0B101\n", "a: 0X1A\n", "a: 0O17\n"] {
		assert!(has_trigger(text), "{text:?}");
	}
	assert!(has_trigger("a: \u{1}\n"));
	assert!(!has_trigger("a: \t\n\r"));
	assert!(has_trigger("\u{feff}a: 1\n"));
	assert!(has_trigger("a: \u{85}\n"));
	assert!(!has_trigger("a: \u{a0}\n"));
}

#[test]
fn judge_leaves_out_the_triggers_and_names_a_difference() {
	for input in [
		"a: \u{feff}1\n",
		"a: \u{1}\n",
		"a: 0X1\n",
		"a: 0b1\n",
		"a: &x 1\nb: &x 2\n",
	] {
		assert_eq!(
			judge(input, "ours", "theirs"),
			Judgement::LeftOut,
			"{input:?}"
		);
	}
	assert_eq!(
		judge(&"[".repeat(101), "ours", "theirs"),
		Judgement::LeftOut
	);
	assert_eq!(judge("a: 1\n", "same", "same"), Judgement::Agree);
	match judge("a: 1\n", "ours", "theirs") {
		Judgement::Differ(text) => {
			assert!(text.contains("reader ours"), "{text}");
			assert!(text.contains("library theirs"), "{text}");
			assert!(text.contains("a: 1"), "{text}");
		}
		other => panic!("{other:?}"),
	}
}

#[test]
fn the_seed_is_the_variable_when_it_is_a_decimal() {
	assert_eq!(seed_from(None, 0x5eed_0005), 0x5eed_0005);
	assert_eq!(seed_from(Some("42"), 0x5eed_0005), 42);
	assert_eq!(seed_from(Some("18446744073709551615"), 1), u64::MAX);
}

#[test]
fn the_derived_seeds_at_the_limit_still_generate_documents() {
	for seed in [u64::MAX, 0, u64::MAX.wrapping_add(1)] {
		let distinct: std::collections::HashSet<String> =
			random_documents(seed, 3_000).into_iter().collect();
		assert!(
			distinct.len() > 1_000,
			"seed {seed}: {} distinct",
			distinct.len()
		);
	}
}

#[test]
fn a_seed_that_is_not_a_decimal_u64_stops_the_test() {
	for text in [
		"abc",
		"-1",
		"0x5eed",
		"12 ",
		"",
		"0",
		"18446744073709551616",
	] {
		let refused = std::panic::catch_unwind(|| seed_from(Some(text), 1));
		assert!(refused.is_err(), "{text:?}");
	}
}

#[test]
fn the_tally_line_names_what_was_compared_and_left_out() {
	assert_eq!(
		Tally::default().line("A"),
		"A: compared 0, left out 0 outside the domain and 0 with a trigger"
	);
	let tally = Tally {
		compared: 3,
		out_of_domain: 2,
		with_trigger: 1,
	};
	assert_eq!(
		tally.line("A"),
		"A: compared 3, left out 2 outside the domain and 1 with a trigger"
	);
}

const REPORT_MODE: &str = "PODUP_YAML_REPORT_CHILD";

/// Run as a child: a test that holds the report and panics, or one that drops it.
/// The parent runs both children and reads their stderr.
#[test]
fn the_seed_report_names_the_seed_only_when_a_test_panics() {
	if let Some(mode) = std::env::var_os(REPORT_MODE) {
		let _report = SeedReport(42);
		if mode == "panic" {
			panic!("the test fails");
		}
		return;
	}
	let exe = std::env::current_exe().expect("the test binary");
	let name = "differential::loader_tests::the_seed_report_names_the_seed_only_when_a_test_panics";
	for mode in ["panic", "quiet"] {
		let output = std::process::Command::new(&exe)
			.args(["--exact", name, "--nocapture", "--test-threads=1"])
			.env(REPORT_MODE, mode)
			.output()
			.expect("run the test binary");
		let stderr = String::from_utf8_lossy(&output.stderr);
		let named =
			stderr.contains("generated documents of seed 42 (set PODUP_YAML_SEED to repeat them)");
		assert_eq!(named, mode == "panic", "{mode}: {stderr}");
	}
}

#[test]
fn a_comparison_with_nothing_in_the_domain_fails() {
	let outside = ["[".repeat(101)];
	let tally = check_a::<Legacy>(&outside).expect("nothing is compared");
	assert_eq!(tally.compared, 0);
	assert!(at_least(&tally, FLOOR_A, "A").is_err());
	let tally = check_b::<Shipped>(&outside, &[], &[]).expect("nothing is compared");
	assert!(at_least(&tally, FLOOR_B, "B").is_err());
}
