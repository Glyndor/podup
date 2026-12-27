use serde::de::IgnoredAny;

use crate::de::{ignored_from_str, value_from_str};
use crate::error::{
	Error, Kind, EXPANSION_LIMIT_EXCEEDED, FLOW_DEPTH_EXCEEDED, MORE_THAN_ONE_DOCUMENT,
	RECURSION_LIMIT_EXCEEDED,
};
use crate::limits::Limits;

/// The value of `input` as the reader builds it, rendered with its error place.
pub(super) fn ours(input: &str, limits: Limits) -> String {
	match value_from_str(input, limits) {
		Ok(value) => format!("ok {value:?}"),
		Err(error) => format!(
			"err {:?} {error}",
			error
				.location()
				.map(|at| (at.index(), at.line(), at.column()))
		),
	}
}

/// The same rendering of the library in use, read with its own defaults.
pub(super) fn old(input: &str) -> String {
	match yaml_serde::from_str::<yaml_serde::Value>(input) {
		Ok(value) => format!("ok {value:?}"),
		Err(error) => format!(
			"err {:?} {error}",
			error
				.location()
				.map(|at| (at.index(), at.line(), at.column()))
		),
	}
}

/// Each input reads the same way with the reader and with the library in use.
pub(super) fn same(inputs: &[&str]) {
	for input in inputs {
		assert_eq!(
			ours(input, Limits::default()),
			old(input),
			"input {input:?}"
		);
	}
}

#[test]
fn y1_plain_quoted_and_empty_scalars_match_the_old_library() {
	same(&[
		"a: 1\nb: true\nc: ~\nd: 1.5\ne: x\nf: \"1\"\ng: -0\nh: .nan\ni: 0755\n",
		"",
		"--- \n",
	]);
}

#[test]
fn y2_integers_past_sixty_four_bits_match_the_old_library() {
	same(&["a: 18446744073709551616\n", "a: -9223372036854775809\n"]);
}

#[test]
fn y3_typed_scalars_match_the_old_library() {
	same(&[
		"a: !!int x\n",
		"a: !!bool yes\n",
		"a: !!float x\n",
		"a: !!null ''\n",
		"a: !!int \"12\"\n",
		"a: !!str 12\n",
		"a: !!python/x 12\n",
		"a: !!int [1]\n",
	]);
}

#[test]
fn y4_local_and_odd_tags_match_the_old_library() {
	same(&[
		"!x 5\n",
		"! 5\n",
		"!x \"5\"\n",
		"!x [1]\n",
		"!x {a: 1}\n",
		"!!map {a: 1}\n",
		"!<%00> 5\n",
		"!<tag:yaml.org,2002:int%00> 5\n",
		"!%C0%80 5\n",
		"%TAG !e! !x-\n---\n!e!y 1\n",
		"a: &x !t 1\nb: *x\n",
	]);
}

#[test]
fn y5_duplicate_keys_match_the_old_library() {
	same(&[
		"a: 1\na: 2\n",
		"1: a\n0x1: b\n",
		"k:\n  a: 1\n  a: 2\n",
		"- {a: 1, a: 2}\n",
		"? [1]\n: a\n? [1]\n: b\n",
		".nan: 1\n.NaN: 2\n",
		"~: 1\nnull: 2\n",
		"true: 1\nTrue: 2\n",
		"<<: {a: 1}\n<<: {b: 1}\n",
		"? !x a\n: 1\n? !x a\n: 2\n",
		"!t {a: 1, a: 2}\n",
	]);
}

#[test]
fn y6_keys_that_are_equal_by_type_match_the_old_library() {
	same(&[
		"1: a\n1.0: b\n",
		"\"<<\": 1\nk: 2\n",
		"b: &b {k: 1}\ns: {<<: *b, j: 2}\n",
		"<<: 5\n",
		"a: &a {k: 1}\nm: {<<: [*a, *a]}\n",
	]);
}

#[test]
fn y7_the_first_error_wins_over_a_later_one_as_in_the_old_library() {
	same(&["a: 1\na: 2\nb: [\n", "b: [1\na: 1\na: 2\n"]);
}

#[test]
fn y8_documents_and_anchors_match_the_old_library() {
	same(&[
		"a: 1\n---\nb: 2\n",
		"a: 1\n---\n[\n",
		"a: 1\n...\n",
		"a: *nope\n",
		"a: &x [*x]\n",
	]);
}

#[test]
fn y9_nesting_at_the_depth_ceiling_matches_the_old_library() {
	let flows = |n: usize| format!("a: {}{}", "[".repeat(n), "]".repeat(n));
	let blocks = |n: usize| format!("{}a\n", "- ".repeat(n));
	same(&[&flows(127), &flows(128), &blocks(128), &blocks(129)]);
}

#[test]
fn y10_alias_chains_at_the_depth_ceiling_match_the_old_library() {
	let chain = |lines: usize| {
		let mut text = String::from("a0: &a0 [1]\n");
		for i in 1..lines {
			text.push_str(&format!("a{i}: &a{i} [*a{}]\n", i - 1));
		}
		text
	};
	same(&[&chain(127), &chain(128)]);
}

#[test]
fn y11_a_key_alias_that_repeats_a_key_matches_the_old_library() {
	same(&["? &k a\n: 1\nm:\n  *k : {z: 1, z: 2}\n"]);
}

#[test]
fn y12_line_breaks_outside_quotes_match_the_old_library() {
	same(&[
		"a: 1\u{85}b: 2\n",
		"a: \"x\u{2028}y\"\n",
		"a: x # c\u{2029}b: 2\n",
	]);
}

#[test]
fn w1_a_flow_nesting_past_the_compose_ceiling_is_refused() {
	let error = value_from_str(&"[".repeat(101), Limits::compose())
		.expect_err("refused by the flow ceiling");
	assert_eq!(error.kind(), Kind::Limit);
	assert!(
		error.to_string().starts_with(FLOW_DEPTH_EXCEEDED),
		"{error}"
	);
}

#[test]
fn w2_an_expansion_past_the_compose_ceiling_is_an_expansion_error() {
	let input = format!(
		"a: &a [{}]\nb: &b [{}]\nc: [{}]\n",
		"x,".repeat(1000),
		"*a,".repeat(100),
		"*b,".repeat(30)
	);
	let error = value_from_str(&input, Limits::compose()).expect_err("refused by the expansion");
	assert_eq!(error.kind(), Kind::Limit);
	assert!(
		error.to_string().starts_with(EXPANSION_LIMIT_EXCEEDED),
		"{error}"
	);
}

#[test]
fn w3_a_duplicate_key_is_refused_even_when_the_expansion_is_counted() {
	let input = "a: &x 1\na: 2\nb: *x\n";
	let error: Error = value_from_str(input, Limits::compose()).expect_err("a duplicate key");
	assert!(error.to_string().starts_with("duplicate entry"), "{error}");
	assert_eq!(ours(input, Limits::compose()), old(input));
}

#[test]
fn k1_deep_input_is_refused_without_overflowing_a_thread_of_two_mebibytes() {
	let handle = std::thread::Builder::new()
		.stack_size(2 * 1024 * 1024)
		.spawn(|| {
			let nested = format!("a: {}{}", "[".repeat(127), "]".repeat(127));
			assert!(value_from_str(&nested, Limits::default()).is_ok());
			let blocks = format!("{}a\n", "- ".repeat(500_000));
			let error = value_from_str(&blocks, Limits::default()).expect_err("refused by depth");
			assert!(
				error.to_string().starts_with(RECURSION_LIMIT_EXCEEDED),
				"{error}"
			);
		})
		.expect("a thread");
	handle.join().expect("no panic on the thread");
}

#[test]
fn i1_skipped_values_match_the_old_library() {
	let deep = format!("{}{}", "[".repeat(1000), "]".repeat(1000));
	for input in [
		deep.as_str(),
		"&a [*a]\n",
		"a: *nope\n",
		"a: 1\n---\nb\n",
		"a: [1\n",
	] {
		let ours = match ignored_from_str(input, Limits::default()) {
			Ok(()) => "ok".to_owned(),
			Err(error) => format!("err {error}"),
		};
		let old = match yaml_serde::from_str::<IgnoredAny>(input) {
			Ok(_) => "ok".to_owned(),
			Err(error) => format!("err {error}"),
		};
		assert_eq!(ours, old, "input {input:?}");
	}
}

/// Ten pairs, `a` to `j`, whose values are `1` to `10` except that the first is
/// `first`.
fn pairs(first: &str) -> String {
	let mut text = format!("a: {first}\n");
	for (index, letter) in "bcdefghij".chars().enumerate() {
		text.push_str(&format!("{letter}: {}\n", index + 2));
	}
	text
}

#[test]
fn e1_a_star_inside_quotes_is_not_charged_as_an_alias() {
	let limits = Limits {
		expanded_nodes: Some(9),
		..Limits::default()
	};
	let plain = pairs("1");
	let quoted = pairs("\"1*\"");
	let expected = value_from_str(&plain, Limits::default()).expect("ten pairs read");
	assert_eq!(
		value_from_str(&plain, limits).expect("ten pairs read"),
		expected
	);
	let expected = value_from_str(&quoted, Limits::default()).expect("the quoted star reads");
	assert_eq!(
		value_from_str(&quoted, limits).expect("a star inside quotes reads"),
		expected
	);
}

#[test]
fn e2_a_real_alias_in_the_same_pairs_is_charged_and_refused() {
	let limits = Limits {
		expanded_nodes: Some(9),
		..Limits::default()
	};
	let text = pairs("&x 1").replace("j: 10", "j: *x");
	assert!(value_from_str(&text, Limits::default()).is_ok());
	let error = value_from_str(&text, limits).expect_err("refused by the expansion");
	assert!(
		error.to_string().starts_with(EXPANSION_LIMIT_EXCEEDED),
		"{error}"
	);
}

#[test]
fn e3_a_star_in_a_comment_is_not_charged_as_an_alias() {
	let text = "# *\na: 1\nb: 2\n";
	let limits = Limits {
		expanded_nodes: Some(3),
		..Limits::default()
	};
	let expected = value_from_str(text, Limits::default()).expect("the comment reads");
	assert_eq!(
		value_from_str(text, limits).expect("a star in a comment reads"),
		expected
	);
}

#[test]
fn e4_an_alias_in_a_second_document_does_not_charge_the_first() {
	let limits = Limits {
		expanded_nodes: Some(1),
		..Limits::default()
	};
	let text = "a: 1\n---\nb: &x 2\nc: *x\n";
	let error = value_from_str(text, limits).expect_err("two documents are refused");
	assert!(
		error.to_string().starts_with(MORE_THAN_ONE_DOCUMENT),
		"{error}"
	);
}
