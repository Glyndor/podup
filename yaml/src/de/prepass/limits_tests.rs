use super::tests::{refused, run};
use super::*;
use crate::de::value_with;
use crate::policy::Shipped;

/// `text` followed by `p` up to `total` bytes.
fn padded(text: &str, total: usize) -> String {
	format!("{text}{}", "p".repeat(total - text.len()))
}

/// Limits with only the size ceiling of an alias document.
fn size(bytes: usize) -> Limits {
	Limits {
		alias_document_bytes: Some(bytes),
		..Limits::default()
	}
}

/// Limits with only an alias count.
fn aliases(count: usize) -> Limits {
	Limits {
		aliases: Some(count),
		..Limits::default()
	}
}

#[test]
fn q01_an_alias_in_a_document_past_the_size_ceiling_is_refused_by_size_first() {
	let limits = Limits {
		aliases: Some(0),
		..size(10)
	};
	assert_eq!(
		refused(&format!("*a\n{}", "p".repeat(20)), &limits),
		"alias document size limit exceeded"
	);
	assert_eq!(refused("*a\n", &limits), "alias limit exceeded");
}

#[test]
fn q02_the_size_ceiling_alone_refuses_a_document_with_an_alias() {
	assert_eq!(
		refused("a: &x 1\nb: *x\n", &size(10)),
		"alias document size limit exceeded"
	);
}

#[test]
fn q03_the_alias_ceiling_alone_refuses_the_second_alias() {
	assert_eq!(
		refused("*a\n*b\n", &aliases(1)),
		"alias limit exceeded at line 2 column 1"
	);
}

#[test]
fn q04_the_flow_ceiling_alone_refuses_the_second_bracket() {
	let limits = Limits {
		flow_depth: Some(1),
		..Limits::default()
	};
	assert_eq!(
		refused("[[", &limits),
		"flow nesting limit exceeded at line 1 column 2"
	);
}

#[test]
fn q05_a_quoted_star_is_not_an_alias_past_the_size_ceiling() {
	let input = padded("a: \"*x\"\n# ", 524_289);
	assert_eq!(run(&input, &Limits::compose()), Ok(()));
}

#[test]
fn q06_an_anchor_without_an_alias_is_not_refused_by_size() {
	let input = padded("a: &x 1\n# ", 524_289);
	assert_eq!(run(&input, &Limits::compose()), Ok(()));
}

#[test]
fn q07_the_size_ceiling_counts_bytes_not_characters() {
	let input = format!("a: &x 1\nb: *x\n# {}", "é".repeat(262_145));
	assert_eq!(input.len(), 524_306);
	assert_eq!(
		refused(&input, &Limits::compose()),
		"alias document size limit exceeded"
	);
}

#[test]
fn q08_the_alias_count_runs_across_documents_of_one_stream() {
	let limits = aliases(1);
	assert_eq!(
		refused("---\n*a\n---\n*b\n", &limits),
		"alias limit exceeded at line 4 column 1"
	);
}

#[test]
fn q09_the_size_ceiling_compares_the_length_argument_not_the_reader() {
	let limits = Limits::compose();
	let alias_free = prepass(Reader::new("a: &x 1\n"), 1_000_000, &limits);
	assert_eq!(alias_free.map_err(|error| error.to_string()), Ok(()));
	let aliased = prepass(Reader::new("a: &x 1\nb: *x\n"), 1_000_000, &limits);
	assert_eq!(
		aliased.map_err(|error| error.to_string()),
		Err("alias document size limit exceeded".to_string())
	);
}

#[test]
fn q10_without_a_ceiling_nothing_is_read_and_an_alias_is_accepted() {
	assert_eq!(run("a: &x 1\nb: *x\n", &Limits::default()), Ok(()));
}

#[test]
fn q11_a_syntax_error_before_the_alias_ends_the_reading_without_a_size_refusal() {
	let input = padded("a: @\nb: *x\n# ", 524_289);
	assert_eq!(run(&input, &Limits::compose()), Ok(()));
}

#[test]
fn q12_a_size_refusal_comes_before_a_flow_refusal_that_follows_an_alias() {
	let input = padded("a: &x 1\nb: *x\nc: ", 524_289);
	let input = format!("{input}{}", "[".repeat(101));
	assert_eq!(
		refused(&input, &Limits::compose()),
		"alias document size limit exceeded"
	);
}

#[test]
fn q13_the_size_refusal_counts_the_whole_stream_across_documents() {
	let input = padded("---\na: 1\n---\nb: *x\n# ", 524_289);
	assert_eq!(
		refused(&input, &Limits::compose()),
		"alias document size limit exceeded"
	);
}

#[test]
fn q14_the_empty_text_is_accepted() {
	assert_eq!(run("", &Limits::compose()), Ok(()));
}

#[test]
fn q15_the_size_ceiling_refuses_an_alias_document_one_byte_over_twenty() {
	let limits = Limits {
		aliases: Some(0),
		..size(20)
	};
	let input = padded("a: &x 1\nb: *x\n# ", 36);
	assert_eq!(
		refused(&input, &limits),
		"alias document size limit exceeded"
	);
	assert_eq!(
		refused("a: &x 1\nb: *x\n", &limits),
		"alias limit exceeded at line 2 column 4"
	);
}

#[test]
fn q16_a_quoted_star_is_accepted_under_the_size_ceiling() {
	let input = padded("a: \"*\"\n# ", 29);
	assert_eq!(run(&input, &size(20)), Ok(()));
}

#[test]
fn q17_a_document_of_exactly_the_size_ceiling_is_accepted_and_one_more_byte_is_not() {
	let base = "a: &x 1\nb: *x\n# pppp";
	assert_eq!(base.len(), 20);
	assert_eq!(run(base, &size(20)), Ok(()));
	let over = format!("{base}p");
	assert_eq!(
		refused(&over, &size(20)),
		"alias document size limit exceeded"
	);
}

#[test]
fn q18_the_pre_pass_is_needed_only_above_the_ceiling_of_a_text_with_a_star() {
	assert!(!must_run_first("*x\n", &Limits::default()));
	let at = format!("*x\n{}", "p".repeat(7));
	assert_eq!(at.len(), 10);
	assert!(!must_run_first(&at, &size(10)));
	let over = format!("{at}p");
	assert!(must_run_first(&over, &size(10)));
}

#[test]
fn q19_a_text_with_a_star_inside_quotes_is_a_candidate_above_the_ceiling() {
	let input = format!("a: \"*\"\n{}", "p".repeat(6));
	assert_eq!(input.len(), 13);
	assert!(must_run_first(&input, &size(10)));
}

#[test]
fn q20_the_pre_pass_is_needed_only_above_forty_bytes_of_a_text_with_a_star() {
	let base = "a: &x 1\nb: *x\n# ";
	let over = padded(base, 41);
	assert!(must_run_first(&over, &size(40)));
	let at = padded(base, 40);
	assert!(!must_run_first(&at, &size(40)));
	assert!(!must_run_first(&over, &Limits::default()));
	let no_star = format!("a: 1\n# {}", "p".repeat(37));
	assert_eq!(no_star.len(), 44);
	assert!(!must_run_first(&no_star, &size(40)));
}

#[test]
fn q21_a_star_in_a_comment_is_read_without_a_size_refusal() {
	let input = format!("# *\n{}", "p".repeat(20));
	assert!(scan(Reader::new(&input), input.len(), &size(10)).is_ok());
}

#[test]
fn q22_the_size_ceiling_counts_bytes_of_a_two_byte_character() {
	let input = format!("a: &x 1\nb: *x\n# {}", "é".repeat(10));
	assert_eq!(input.len(), 36);
	assert_eq!(
		refused(&input, &size(30)),
		"alias document size limit exceeded"
	);
	assert!(must_run_first(&input, &size(30)));
	assert_eq!(
		value_with::<Shipped>(&input, size(20)).map_err(|error| error.to_string()),
		Err("alias document size limit exceeded".to_string())
	);
}

#[test]
fn q23_the_pre_pass_of_a_text_with_a_candidate_star_is_run_before_the_read() {
	let input = format!("a: &x 1\nb: *x\n# {}", "p".repeat(25));
	assert!(must_run_first(&input, &size(40)));
}

#[test]
fn q24_a_quoted_star_over_the_ceiling_is_read_without_refusal() {
	let input = format!("a: \"{}\"\n", "*".repeat(600_000));
	assert!(must_run_first(&input, &Limits::compose()));
	assert!(value_with::<Shipped>(&input, Limits::compose()).is_ok());
}

#[test]
fn q25_a_document_without_aliases_over_the_ceiling_needs_no_pre_pass() {
	let input = format!("# {}", "x".repeat(600_000));
	assert!(!must_run_first(&input, &Limits::compose()));
	assert!(value_with::<Shipped>(&input, Limits::compose()).is_ok());
}

#[test]
fn q26_a_syntax_error_before_the_alias_leaves_the_refusal_to_the_loader() {
	let input = padded("a: @\nb: *x\n# ", 23);
	assert_eq!(run(&input, &size(20)), Ok(()));
	let error = value_with::<Shipped>(&input, size(20)).expect_err("refused");
	assert_ne!(error.to_string(), "alias document size limit exceeded");
}

#[test]
fn q27_the_scan_refuses_a_document_shorter_than_its_size_ceiling_only_on_its_count() {
	let limits = Limits {
		aliases: Some(0),
		..size(10)
	};
	let input = "a: &x 1\nb: *x\n";
	assert_eq!(
		scan(Reader::new(input), input.len(), &limits)
			.map_err(|error| error.to_string())
			.expect_err("refused"),
		"alias document size limit exceeded"
	);
}

#[test]
fn q28_a_syntax_error_before_the_alias_is_not_a_size_refusal_in_the_scan() {
	let input = "a: @\nb: *x\n";
	assert!(scan(Reader::new(input), input.len(), &size(10)).is_ok());
}

#[test]
fn q29_a_two_byte_character_counts_for_two_in_the_size_ceiling() {
	let input = "a: &x é\nb: *x\n";
	assert_eq!(input.len(), 15);
	assert_eq!(
		scan(Reader::new(input), input.len(), &size(14)).map_err(|error| error.to_string()),
		Err("alias document size limit exceeded".to_string())
	);
	assert!(scan(Reader::new(input), input.len(), &size(15)).is_ok());
}

#[test]
fn q30_an_alias_document_of_zero_bytes_is_refused_at_any_length() {
	let input = "*x\n";
	assert_eq!(
		scan(Reader::new(input), input.len(), &size(0)).map_err(|error| error.to_string()),
		Err("alias document size limit exceeded".to_string())
	);
}

#[test]
fn q31_a_length_argument_of_zero_passes_the_size_ceiling() {
	let limits = size(4);
	assert!(prepass(Reader::new("a: &x 1\nb: *x\n"), 0, &limits).is_ok());
}

#[test]
fn q32_a_flow_refusal_without_an_alias_is_the_flow_message() {
	let limits = Limits {
		flow_depth: Some(100),
		..size(20)
	};
	let input = format!("c: {}", "[".repeat(101));
	assert_eq!(
		refused(&input, &limits),
		"flow nesting limit exceeded at line 1 column 104"
	);
}

#[test]
fn q33_a_flow_refusal_after_an_alias_gives_the_size_message_over_the_ceiling() {
	let limits = Limits {
		flow_depth: Some(100),
		..size(20)
	};
	let input = format!("a: &x 1\nb: *x\nc: {}", "[".repeat(101));
	assert_eq!(
		refused(&input, &limits),
		"alias document size limit exceeded"
	);
}

#[test]
fn q34_a_flow_refusal_inside_a_document_that_has_no_alias_is_not_size_refused() {
	let limits = Limits {
		flow_depth: Some(100),
		..size(20)
	};
	let input = format!("a: &x 1\nb: {}]\nc: *x\n", "[".repeat(101));
	assert_eq!(
		refused(&input, &limits),
		"flow nesting limit exceeded at line 2 column 104"
	);
}

#[test]
fn q35_a_star_in_quotes_after_an_earlier_flow_refusal_is_not_an_alias() {
	let limits = Limits {
		flow_depth: Some(100),
		..size(20)
	};
	let input = format!("{}\na: \"*{}\"\n", "[".repeat(101), "p".repeat(20));
	assert_eq!(
		refused(&input, &limits),
		"flow nesting limit exceeded at line 1 column 101"
	);
}

#[test]
fn q36_a_flow_depth_of_two_is_refused_at_the_third_bracket() {
	let limits = Limits {
		flow_depth: Some(2),
		..Limits::default()
	};
	assert_eq!(
		refused("[[[[", &limits),
		"flow nesting limit exceeded at line 1 column 3"
	);
}

#[test]
fn q37_a_star_in_a_comment_is_read_without_a_size_refusal_through_the_reader() {
	let input = format!("a: 1\n# *{}", "p".repeat(37));
	assert!(must_run_first(&input, &size(40)));
	assert!(value_with::<Shipped>(&input, size(40)).is_ok());
}

#[test]
fn q38_an_anchor_without_an_alias_over_the_ceiling_is_accepted() {
	let input = padded("a: &x 1\n# ", 40);
	assert_eq!(run(&input, &size(20)), Ok(()));
}
