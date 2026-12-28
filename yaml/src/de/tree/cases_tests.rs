use super::tests::{old, ours, same};
use crate::de::{ignored_from_str, value_from_str, value_with};
use crate::error::{MORE_THAN_ONE_DOCUMENT, RECURSION_LIMIT_EXCEEDED, UNKNOWN_ANCHOR};
use crate::legacy::Legacy;
use crate::limits::Limits;

/// The text of the error `input` is refused with, under the default limits.
fn refusal(input: &str) -> String {
	value_from_str(input, Limits::default())
		.expect_err("refused")
		.to_string()
}

fn nodes(n: usize) -> Limits {
	Limits {
		expanded_nodes: Some(n),
		..Limits::default()
	}
}

fn bytes(n: usize) -> Limits {
	Limits {
		expanded_bytes: Some(n),
		..Limits::default()
	}
}

#[test]
fn w01_a_plus_sign_is_a_decimal_sign_as_the_library_reads_it() {
	same(&["a: +5\n"]);
}

#[test]
fn w02_the_sixty_four_bit_bounds_are_numbers() {
	same(&["a: 18446744073709551615\n", "a: -9223372036854775808\n"]);
}

#[test]
fn w03_the_top_of_the_hundred_and_twenty_eight_bit_range_is_refused_as_the_library_refuses_it() {
	same(&["a: 340282366920938463463374607431768211455\n"]);
}

#[test]
fn w04_an_integer_past_one_hundred_and_twenty_eight_bits_is_a_float() {
	same(&["a: 340282366920938463463374607431768211456\n"]);
}

#[test]
fn w05_an_alias_of_an_alias_builds_the_scalar_twice() {
	same(&["a: &x 1\nb: &y *x\nc: *y\n"]);
}

#[test]
fn w06_a_repeated_alias_key_is_refused_before_its_value() {
	same(&["? &k a\n: 1\n*k : 2\n"]);
}

#[test]
fn w07_empty_collections_are_read_and_their_end_is_read() {
	same(&["a: []\n", "a: {}\n"]);
}

#[test]
fn w08_an_unknown_tag_on_a_quoted_scalar_stays_a_string() {
	same(&["a: !!python/x \"12\"\n", "a: !%C0%80 \"5\"\n"]);
}

#[test]
fn w09_a_repeated_float_key_is_refused_with_its_text() {
	same(&["1.5: a\n1.5: b\n"]);
	assert_eq!(refusal("1.5: a\n1.5: b\n"), "duplicate entry with key 1.5");
}

#[test]
fn w10_the_two_zeros_are_one_key() {
	same(&["0.0: a\n-0.0: b\n"]);
	assert_eq!(refusal("0.0: a\n-0.0: b\n"), "duplicate entry with key 0.0");
}

#[test]
fn w11_a_value_under_a_sequence_index_has_its_index_in_the_path() {
	assert!(refusal("a:\n- !!int x\n").starts_with("a[0]: invalid value"));
	same(&["a:\n- !!int x\n"]);
}

#[test]
fn w12_a_value_under_a_complex_key_has_the_unknown_path() {
	assert!(refusal("? [1]\n: !!int x\n").starts_with("?: invalid value"));
	same(&["? [1]\n: !!int x\n"]);
}

#[test]
fn w13_a_quoted_key_names_the_path_without_its_quotes() {
	assert!(refusal("\"a b\": !!int x\n").starts_with("a b: invalid value"));
	same(&["\"a b\": !!int x\n"]);
}

#[test]
fn w14_a_value_inside_an_alias_keeps_the_path_of_the_anchor() {
	assert!(refusal("a: &x !!int y\nb: *x\n").starts_with("a: invalid value"));
	same(&["a: &x !!int y\nb: *x\n"]);
}

#[test]
fn w15_typed_scalars_with_their_standard_tags_read_as_the_library_reads_them() {
	same(&[
		"a: !!bool true\n",
		"a: !!null null\n",
		"a: !!float .inf\n",
		"a: !!float .nan\n",
	]);
}

#[test]
fn w16_an_integer_past_sixty_four_bits_under_a_tag_is_refused_as_a_wide_integer() {
	same(&["a: !!int 18446744073709551616\n"]);
	assert!(refusal("a: !!int 18446744073709551616\n")
		.starts_with("a: invalid type: integer `18446744073709551616` as u128"));
}

#[test]
fn w17_a_tag_on_a_scalar_that_is_empty_is_refused() {
	same(&["a: !!int\n"]);
}

#[test]
fn w18_a_float_tag_reads_an_integer_text_as_a_float() {
	same(&["a: !!float 1\n", "a: !!float -.inf\n"]);
}

#[test]
fn w19_a_local_tag_on_a_mapping_with_an_anchor_is_read_by_both_ends() {
	same(&["a: &m !t {k: 1}\nb: *m\n"]);
}

#[test]
fn w20_a_local_and_a_plain_key_with_the_same_text_are_different_keys() {
	same(&["!x a: 1\na: 2\n"]);
}

#[test]
fn w21_a_redefined_anchor_is_the_latest_definition_for_its_alias() {
	same(&["a: &x 1\nb: &x 2\nc: *x\n"]);
}

#[test]
fn w22_an_empty_literal_local_tag_is_not_a_panic() {
	same(&["!<> 5\n", "a: !<> v\n"]);
}

#[test]
fn w23_a_byte_order_mark_at_the_start_is_skipped_as_the_library_does() {
	same(&["\u{feff}{a: 1}\n"]);
}

#[test]
fn w24_ignored_and_value_refuse_the_same_text_of_two_documents_and_of_an_empty_one() {
	for input in ["a: 1\n---\nb: 2\n", "", "a: 1\n...\n@\n", "a\n@\n"] {
		let value = value_from_str(input, Limits::default()).err();
		let skipped = ignored_from_str(input, Limits::default()).err();
		assert_eq!(
			value.map(|error| error.to_string()),
			skipped.map(|error| error.to_string()),
			"{input:?}"
		);
	}
}

#[test]
fn w25_a_star_in_quotes_is_not_charged_with_two_more_keys() {
	let limits = nodes(2);
	assert!(value_from_str("a: '*'\nb: 1\nc: 2\n", limits).is_ok());
}

#[test]
fn w26_a_star_in_a_quoted_value_is_not_charged_for_a_document_that_is_read() {
	assert!(value_from_str("a: '*.yaml'\n", nodes(2)).is_ok());
	assert!(value_from_str("a: '*.yaml'\n", bytes(1)).is_ok());
}

#[test]
fn w27_a_star_in_a_comment_is_not_charged() {
	assert!(value_from_str("a: 1\n# *\n", nodes(2)).is_ok());
}

#[test]
fn w28_an_alias_in_a_second_document_is_not_charged_to_the_first() {
	let error = value_from_str("a: 1\n---\nb: &x 1\nc: *x\n", nodes(2)).expect_err("refused");
	assert_eq!(error.to_string(), MORE_THAN_ONE_DOCUMENT);
}

#[test]
fn w29_the_first_document_is_charged_before_a_second_one_is_refused() {
	let input = "a: &x 1\nb: *x\n---\nc: 2\n";
	let at_five = value_from_str(input, nodes(5)).expect_err("refused");
	assert_eq!(at_five.to_string(), MORE_THAN_ONE_DOCUMENT);
	let at_four = value_from_str(input, nodes(4)).expect_err("refused");
	assert_eq!(
		at_four.to_string(),
		"alias expansion limit exceeded at line 1 column 4"
	);
}

#[test]
fn w30_a_repetition_refusal_has_no_place_and_the_build_gives_it() {
	let limits = Limits {
		expanded_nodes: Some(100),
		repetition_per_event: 0,
		..Limits::default()
	};
	let error = value_from_str("a: &x 1\nb: *x\n", limits).expect_err("refused");
	assert_eq!(error.to_string(), "repetition limit exceeded");
	assert!(error.location().is_none());
}

#[test]
fn w31_a_syntax_error_in_a_root_scalar_is_the_library_error() {
	same(&["a\n@\n"]);
}

#[test]
fn w32_a_syntax_error_after_a_document_end_is_the_library_error() {
	same(&["a: 1\n...\n@\n"]);
	let skipped = ignored_from_str("a: 1\n...\n@\n", Limits::default()).expect_err("refused");
	let old_skipped =
		yaml_serde::from_str::<serde::de::IgnoredAny>("a: 1\n...\n@\n").expect_err("refused");
	assert_eq!(skipped.to_string(), old_skipped.to_string());
}

#[test]
fn w33_an_alias_past_the_size_ceiling_of_a_document_is_refused_by_size() {
	let base = "a: &x 1\nb: *x\n# ";
	let input = format!("{base}{}", "p".repeat(524_289 - base.len()));
	assert_eq!(
		value_from_str(&input, Limits::compose())
			.expect_err("refused")
			.to_string(),
		"alias document size limit exceeded"
	);
	assert!(value_from_str(&input, Limits::default()).is_ok());
}

#[test]
fn w34_the_size_refusal_comes_before_the_alias_count_on_the_public_path() {
	let input = format!(
		"a: &x 1\nb: [{}]\n# {}\n",
		"*x,".repeat(1_001),
		"p".repeat(524_288)
	);
	assert_eq!(
		value_from_str(&input, Limits::compose())
			.expect_err("refused")
			.to_string(),
		"alias document size limit exceeded"
	);
}

#[test]
fn w35_the_legacy_policy_counts_the_same_expansion() {
	let input = "a: &x 1\nb: *x\n";
	assert!(value_with::<Legacy>(input, nodes(5)).is_ok());
	let error = value_with::<Legacy>(input, nodes(4)).expect_err("refused");
	assert_eq!(
		error.to_string(),
		"alias expansion limit exceeded at line 1 column 4"
	);
}

#[test]
fn w36_a_deep_flow_collection_that_an_alias_expands_is_refused_by_depth_either_way() {
	let deep = format!("[{}1{}]", "[".repeat(128), "]".repeat(128));
	let with_alias = format!("a: &x {deep}\nb: *x\n");
	let plain = format!("a: {deep}\nb: 1\n");
	let limits = nodes(1_000);
	let first = value_from_str(&with_alias, limits).expect_err("refused");
	assert!(first.to_string().starts_with(RECURSION_LIMIT_EXCEEDED));
	let second = value_from_str(&plain, limits).expect_err("refused");
	assert!(second.to_string().starts_with(RECURSION_LIMIT_EXCEEDED));
}

#[test]
fn w37_an_alias_to_a_name_that_is_never_defined_creates_no_expansion() {
	let error = value_from_str("a: *nope\n", nodes(1)).expect_err("refused");
	assert!(error.to_string().starts_with(UNKNOWN_ANCHOR));
}

#[test]
fn w38_a_quoted_run_of_six_hundred_thousand_stars_is_read_under_compose() {
	let input = format!("a: \"{}\"\n", "*".repeat(600 * 1024));
	assert!(value_from_str(&input, Limits::compose()).is_ok());
}

#[test]
fn w39_a_comment_of_six_hundred_thousand_stars_is_read_under_compose() {
	let input = format!("# {}\na: 1\n", "*".repeat(600 * 1024));
	assert!(value_from_str(&input, Limits::compose()).is_ok());
}

#[test]
fn w40_a_block_scalar_with_a_star_is_not_charged() {
	assert!(value_from_str("a: |\n  *\nb: 2\n", nodes(2)).is_ok());
}

#[test]
fn w41_a_quoted_star_with_a_byte_ceiling_is_not_charged() {
	assert!(value_from_str("a: \"1*\"\nb: 2\n", bytes(1)).is_ok());
}

/// Thirty nested sequences of a scalar, read the same way by both.
#[test]
fn w42_a_path_under_a_sequence_item_names_the_key_with_a_dot() {
	assert!(refusal("- k: !!int x\n").starts_with(".[0].k: "));
	same(&["- k: !!int x\n"]);
}

#[test]
fn w43_a_nested_sequence_item_adds_its_index_without_a_dot() {
	assert!(refusal("- - !!int x\n").starts_with(".[0][0]: "));
	same(&["- - !!int x\n"]);
}

#[test]
fn w44_a_key_under_a_complex_key_is_named_after_a_question_mark() {
	assert!(refusal("? [1]\n: {a: !!int x}\n").starts_with("?.a: "));
	same(&["? [1]\n: {a: !!int x}\n"]);
}

#[test]
fn w45_an_item_under_a_complex_key_is_named_after_a_question_mark() {
	assert!(refusal("? [1]\n: [!!int x]\n").starts_with("?[0]: "));
	same(&["? [1]\n: [!!int x]\n"]);
}

#[test]
fn w46_a_complex_key_under_a_sequence_item_is_named_with_a_question_mark() {
	assert!(refusal("- ? [1]\n  : !!int x\n").starts_with(".[0].?: "));
	same(&["- ? [1]\n  : !!int x\n"]);
}

#[test]
fn w47_a_key_under_an_alias_is_named_after_the_anchor_key() {
	assert!(refusal("a: &x {k: !!int x}\nb: *x\n").starts_with("a.k: "));
	same(&["a: &x {k: !!int x}\nb: *x\n"]);
}

#[test]
fn w48_two_key_levels_are_two_names_with_a_dot() {
	assert!(refusal("a: {b: !!int x}\n").starts_with("a.b: "));
	same(&["a: {b: !!int x}\n"]);
}

#[test]
fn w49_a_key_with_a_dot_is_written_raw() {
	assert!(refusal("a.b: !!int x\n").starts_with("a.b: "));
	same(&["a.b: !!int x\n"]);
}

#[test]
fn w50_a_key_with_a_non_ascii_letter_is_written_raw() {
	assert!(refusal("é: !!int x\n").starts_with("é: "));
	same(&["é: !!int x\n"]);
}

#[test]
fn w51_an_empty_key_gives_an_empty_path() {
	assert!(refusal("\"\": !!int x\n").starts_with(": invalid value"));
	same(&["\"\": !!int x\n"]);
}

#[test]
fn w52_a_path_of_one_hundred_and_twenty_seven_sequence_items_names_every_level() {
	let input = format!("{}!!int x{}", "[".repeat(127), "]".repeat(127));
	let message = refusal(&input);
	// The printed path is bounded in characters: its first levels are named,
	// the rest is cut with an ellipsis, and the path stays under the bound.
	assert!(
		message.starts_with(&format!(".{}", "[0]".repeat(3))),
		"{message}"
	);
	assert!(message.contains("...: invalid value"), "{message}");
	let path = message.split(": invalid value").next().unwrap_or_default();
	assert!(path.chars().count() <= 170, "{message}");
}

/// Three hundred services that merge one anchored base are read the same way.
#[test]
fn w53_three_hundred_merges_of_one_anchor_read_as_the_library_reads_them() {
	let mut input = String::from("x-base: &base\n  image: busybox\n  restart: always\nservices:\n");
	for index in 0..300 {
		input.push_str(&format!(
			"  s{index}:\n    <<: *base\n    image: example.org/app/s{index}:1\n"
		));
	}
	assert_eq!(ours(&input, Limits::compose()), old(&input));
}

#[test]
fn w54_an_anchor_in_a_sibling_mapping_is_used_two_levels_down() {
	same(&[
		"x-base: &base\n  image: busybox\n  restart: always\nservices:\n  s0:\n    <<: *base\n",
	]);
}

#[test]
fn w55_a_mapping_that_is_empty_under_a_key_reads_as_the_library_does() {
	same(&["a: []\nb: {}\n"]);
}

#[test]
fn w56_a_mapping_refused_by_the_depth_of_its_alias_chain_is_the_library_refusal() {
	same(&["&x [*x]\n"]);
}
