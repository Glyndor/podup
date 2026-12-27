use super::*;
use crate::de::{value_pre_first, value_with};
use crate::policy::Shipped;
use crate::value::Value;

pub(super) fn run(input: &str, limits: &Limits) -> Result<(), String> {
	prepass(Reader::new(input), input.len(), limits).map_err(|error| error.to_string())
}

pub(super) fn refused(input: &str, limits: &Limits) -> String {
	run(input, limits).expect_err("refused")
}

#[test]
fn p01_a_flow_nesting_of_one_hundred_is_accepted() {
	let input = "[".repeat(100) + &"]".repeat(100);
	assert_eq!(run(&input, &Limits::compose()), Ok(()));
}

#[test]
fn p02_a_flow_nesting_of_one_hundred_and_one_is_refused_at_the_bracket() {
	assert_eq!(
		refused(&"[".repeat(101), &Limits::compose()),
		"flow nesting limit exceeded at line 1 column 101"
	);
}

#[test]
fn p03_brackets_in_a_quoted_or_block_scalar_or_a_comment_do_not_count() {
	let limits = Limits::compose();
	let inputs = [
		format!("a: \"{}\"\n", "[".repeat(101)),
		format!("# {}", "[".repeat(101)),
		format!("a: |\n  {}\n", "[".repeat(101)),
	];
	for input in &inputs {
		assert_eq!(run(input, &limits), Ok(()), "{input:?}");
	}
}

#[test]
fn p04_one_thousand_aliases_are_accepted() {
	let limits = Limits::compose();
	for count in [999, 1_000] {
		let input = format!("a: &x 1\nb: [{}]\n", "*x,".repeat(count));
		assert_eq!(run(&input, &limits), Ok(()), "{count}");
	}
}

#[test]
fn p05_one_thousand_and_one_aliases_are_refused_at_the_alias() {
	let input = format!("a: &x 1\nb: [{}]\n", "*x,".repeat(1_001));
	assert_eq!(
		refused(&input, &Limits::compose()),
		"alias limit exceeded at line 2 column 3005"
	);
}

#[test]
fn p06_aliases_written_in_a_block_scalar_are_not_counted() {
	let input = format!("a: |\n  {}\n", "*x ".repeat(2_000));
	assert_eq!(run(&input, &Limits::compose()), Ok(()));
}

#[test]
fn p07_an_alias_after_a_plain_scalar_is_counted_and_accepted() {
	let input = "a: &x 1\nb: x 'y\nc: *x\n";
	assert_eq!(run(input, &Limits::compose()), Ok(()));
}

#[test]
fn p08_a_document_with_aliases_is_accepted_at_the_size_ceiling_and_refused_one_byte_over() {
	let base = "a: &x 1\nb: *x\n# ";
	let at = format!("{base}{}", "p".repeat(524_288 - base.len()));
	assert_eq!(at.len(), 524_288);
	assert_eq!(run(&at, &Limits::compose()), Ok(()));
	let over = format!("{at}p");
	assert_eq!(
		refused(&over, &Limits::compose()),
		"alias document size limit exceeded"
	);
}

#[test]
fn p09_a_large_document_without_aliases_is_accepted() {
	let input = format!("# {}", "x".repeat(1 << 20));
	assert_eq!(run(&input, &Limits::compose()), Ok(()));
}

#[test]
fn p10_the_size_refusal_comes_before_the_alias_count_refusal() {
	let mut input = format!("a: &x 1\nb: [{}]\n", "*x,".repeat(1_001));
	input.push_str("# ");
	input.push_str(&"p".repeat(512 * 1024));
	assert_eq!(
		refused(&input, &Limits::compose()),
		"alias document size limit exceeded"
	);
}

#[test]
fn p11_a_syntax_error_ends_the_reading_before_a_later_bracket() {
	let input = format!("a: @\nb: {}", "[".repeat(101));
	assert_eq!(run(&input, &Limits::compose()), Ok(()));
}

#[test]
fn p12_a_flow_refusal_before_a_syntax_error_is_returned() {
	let input = format!("a: {} @", "[".repeat(101));
	assert!(refused(&input, &Limits::compose()).starts_with("flow nesting limit exceeded"));
}

#[test]
fn p13_nothing_is_read_under_the_default_limits() {
	assert_eq!(run(&"[".repeat(1_000), &Limits::default()), Ok(()));
}

/// The alias count is kept across the document marker: 600 aliases in the first
/// document and 401 in the second make 1001, so the refusal is at the 401st alias
/// of the second document, at column 5 + 3 * 400 = 1205 of line 4.
#[test]
fn p14_the_alias_count_runs_across_documents_and_refuses_the_1001st() {
	let input = format!(
		"a: &x 1\nb: [{}]\n---\nd: [{}]\n",
		"*x,".repeat(600),
		"*x,".repeat(401)
	);
	assert_eq!(
		refused(&input, &Limits::compose()),
		"alias limit exceeded at line 4 column 1205"
	);
}

/// The full scan of `input`, with every token read and none skipped.
fn full(input: &str, limits: &Limits) -> Result<(), Error> {
	scan(Reader::new(input), input.len(), limits)
}

/// The text and the mark of a refusal, or `None` when nothing is refused.
type Refusal = (String, Option<(usize, usize, usize)>);

fn refusal_at(error: &Error) -> Refusal {
	let mark = error
		.location()
		.map(|at| (at.index(), at.line(), at.column()));
	(error.to_string(), mark)
}

fn refusal_of<T>(result: Result<T, Error>) -> Option<Refusal> {
	result.err().map(|error| refusal_at(&error))
}

/// The pre-pass and the full scan refuse `input` in the same way, and the
/// refusal they agree on is returned.
fn agrees(input: &str, limits: &Limits) -> Option<Refusal> {
	let fast = refusal_of(prepass(Reader::new(input), input.len(), limits));
	assert_eq!(
		fast,
		refusal_of(full(input, limits)),
		"{input:?} {limits:?}"
	);
	fast
}

#[test]
fn p15_the_flow_ceiling_refuses_one_above_and_not_at_or_below() {
	let limits = Limits::compose();
	for (count, refused) in [(99, false), (100, false), (101, true)] {
		let input = "[".repeat(count) + &"]".repeat(count);
		assert_eq!(agrees(&input, &limits).is_some(), refused, "{count}");
	}
}

#[test]
fn p16_the_alias_ceiling_refuses_one_above_and_not_at_or_below() {
	let limits = Limits::compose();
	for (count, refused) in [(999, false), (1_000, false), (1_001, true)] {
		let input = format!("a: &x 1\nb: [{}]\n", "*x,".repeat(count));
		assert_eq!(agrees(&input, &limits).is_some(), refused, "{count}");
	}
}

#[test]
fn p17_the_document_size_ceiling_refuses_one_byte_above_when_an_alias_is_read() {
	let limits = Limits {
		alias_document_bytes: Some(40),
		..Limits::default()
	};
	let base = "a: &x 1\nb: *x\n# ";
	for length in [39, 40, 41] {
		let input = format!("{base}{}", "p".repeat(length - base.len()));
		let refusal = agrees(&input, &limits).map(|(text, _)| text);
		let expected = (length > 40).then(|| ALIAS_DOCUMENT_BYTES_EXCEEDED.to_owned());
		assert_eq!(refusal, expected, "{length}");
	}
}

#[test]
fn p18_the_document_size_ceiling_does_not_refuse_a_long_text_without_an_alias() {
	let limits = Limits {
		alias_document_bytes: Some(40),
		..Limits::default()
	};
	let input = format!("a: 1\n# {}", "p".repeat(100));
	assert_eq!(agrees(&input, &limits), None);
	assert_eq!(run(&input, &limits), Ok(()));
}

#[test]
fn p19_stars_and_brackets_past_the_ceilings_in_scalars_and_comments_do_not_refuse() {
	let stars = "*".repeat(1_001);
	let brackets = "[".repeat(101);
	let inputs = [
		format!("a: \"{stars}{brackets}\"\n"),
		format!("a: '{stars}{brackets}'\n"),
		format!("a: |\n  {stars}\n  {brackets}\n"),
		format!("a: >\n  {stars}\n  {brackets}\n"),
		format!("a: x{stars}{brackets}\n"),
		format!("# {stars}{brackets}\na: 1\n"),
	];
	let limits = Limits::compose();
	for input in &inputs {
		assert_eq!(agrees(input, &limits), None, "{input:?}");
		assert!(run(input, &limits).is_ok(), "{input:?}");
	}
}

#[test]
fn p20_a_long_quoted_star_run_does_not_refuse_a_document_without_an_alias() {
	let input = format!("a: \"{}\"\n", "*".repeat(600 * 1024));
	assert_eq!(agrees(&input, &Limits::compose()), None);
	assert_eq!(run(&input, &Limits::compose()), Ok(()));
}

#[test]
fn p21_default_compose_and_single_field_limits_agree_with_the_full_scan() {
	let expanded_only = Limits {
		expanded_nodes: Some(1),
		..Limits::default()
	};
	assert_eq!(run("a: &x 1\nb: [*x,*x]\n", &Limits::default()), Ok(()));
	assert_eq!(agrees("[[[[", &expanded_only), None);
	let flow = Limits {
		flow_depth: Some(2),
		..Limits::default()
	};
	assert!(agrees("[[[", &flow).is_some_and(|(text, _)| text.starts_with("flow nesting")));
	let aliases = Limits {
		aliases: Some(1),
		..Limits::default()
	};
	assert!(agrees("a: &x 1\nb: [*x,*x]\n", &aliases)
		.is_some_and(|(text, _)| text.starts_with("alias limit")));
	let size = Limits {
		alias_document_bytes: Some(4),
		..Limits::default()
	};
	assert!(agrees("a: &x 1\nb: *x\n", &size)
		.is_some_and(|(text, _)| text == ALIAS_DOCUMENT_BYTES_EXCEEDED));
	for limits in [Limits::compose(), Limits::default()] {
		assert_eq!(agrees("a: &x 1\nb: [*x,*x]\n", &limits), None);
	}
}

/// A linear congruential generator, so that the generated texts are the same on
/// every run.
struct Lcg(u64);

impl Lcg {
	fn draw(&mut self) -> usize {
		self.0 = self
			.0
			.wrapping_mul(6_364_136_223_846_793_005)
			.wrapping_add(1_442_695_040_888_963_407);
		usize::try_from(self.0 >> 33).unwrap_or(0)
	}

	fn below(&mut self, bound: usize) -> usize {
		self.draw() % bound
	}
}

/// A random ceiling from 0 to 4, or none.
fn ceiling(rng: &mut Lcg) -> Option<usize> {
	match rng.below(6) {
		5 => None,
		value => Some(value),
	}
}

/// The 20,000 generated texts, each with the limits it is read under: a random
/// ceiling for flow depth, aliases, document bytes, expanded nodes and expanded
/// bytes.
fn generated() -> Vec<(String, Limits)> {
	const ALPHABET: &[u8] = b"*[]{},:-'\"# \na&";
	let mut rng = Lcg(0x5eed_1e55);
	(0..20_000)
		.map(|_| {
			let length = rng.below(61);
			let bytes: Vec<u8> = (0..length)
				.map(|_| ALPHABET[rng.below(ALPHABET.len())])
				.collect();
			let input = String::from_utf8(bytes).expect("the alphabet is ASCII");
			let limits = Limits {
				flow_depth: ceiling(&mut rng),
				aliases: ceiling(&mut rng),
				alias_document_bytes: ceiling(&mut rng),
				expanded_nodes: ceiling(&mut rng),
				expanded_bytes: ceiling(&mut rng),
				..Limits::default()
			};
			(input, limits)
		})
		.collect()
}

#[test]
fn p22_the_pre_pass_and_the_full_scan_refuse_the_same_texts_on_20000_generated_inputs() {
	let (mut refused, mut accepted) = (0usize, 0usize);
	for (input, limits) in generated() {
		if agrees(&input, &limits).is_some() {
			refused += 1;
		} else {
			accepted += 1;
		}
	}
	assert!(refused > 1_000, "refusals: {refused}");
	assert!(accepted > 1_000, "accepted: {accepted}");
}

/// The value or the refusal of `value_with`, with the refusal's text and mark.
fn outcome(result: Result<Value, Error>) -> Result<Value, Refusal> {
	result.map_err(|error| refusal_at(&error))
}

/// The reading in the order `single` has now and in the order before it, which
/// must give the same value or the same refusal. The order it has now is returned.
fn both_orders(input: &str, limits: Limits) -> Result<Value, Refusal> {
	let now = outcome(value_with::<Shipped>(input, limits));
	let before = outcome(value_pre_first::<Shipped>(input, limits));
	assert_eq!(now, before, "{input:?} {limits:?}");
	now
}

#[test]
fn p23_the_reading_in_either_order_gives_the_same_value_or_refusal_on_20000_generated_inputs() {
	let (mut refused, mut values) = (0usize, 0usize);
	for (input, limits) in generated() {
		match both_orders(&input, limits) {
			Ok(_) => values += 1,
			Err(_) => refused += 1,
		}
	}
	assert!(refused > 1_000, "refusals: {refused}");
	assert!(values > 1_000, "values: {values}");
}

#[test]
fn p24_a_syntax_error_before_a_refused_flow_level_is_the_syntax_error_in_both_orders() {
	let input = format!("a: @\nb: {}", "[".repeat(101));
	let syntax = outcome(value_with::<Shipped>(&input, Limits::default()));
	assert!(syntax.is_err());
	assert_eq!(both_orders(&input, Limits::compose()), syntax);
}

#[test]
fn p25_a_flow_refusal_before_a_syntax_error_is_the_refusal_in_both_orders() {
	let input = format!("a: {} @", "[".repeat(101));
	let refusal = both_orders(&input, Limits::compose()).expect_err("refused");
	assert_eq!(
		refusal.0,
		"flow nesting limit exceeded at line 1 column 104"
	);
}

#[test]
fn p26_aliases_before_and_after_a_syntax_error_are_handled_the_same_in_both_orders() {
	let aliases = "*x,".repeat(1_001);
	let before = format!("a: @ &x\nb: [{aliases}]\n");
	let syntax = outcome(value_with::<Shipped>(&before, Limits::default()));
	assert!(syntax.is_err());
	assert_eq!(both_orders(&before, Limits::compose()), syntax);
	let after = format!("a: &x 1\nb: [{aliases}] @\n");
	let refusal = both_orders(&after, Limits::compose()).expect_err("refused");
	assert_eq!(refusal.0, "alias limit exceeded at line 2 column 3005");
}

#[test]
fn p27_a_second_document_past_the_flow_ceiling_is_refused_in_both_orders() {
	let input = format!("a: 1\n---\nb: {}{}\n", "[".repeat(101), "]".repeat(101));
	let refusal = both_orders(&input, Limits::compose()).expect_err("refused");
	assert!(
		refusal.0.starts_with("flow nesting limit exceeded"),
		"{refusal:?}"
	);
}

#[test]
fn p28_a_document_error_with_an_alias_over_the_size_ceiling_is_the_size_refusal_in_both_orders() {
	let limits = Limits {
		alias_document_bytes: Some(20),
		..Limits::default()
	};
	let input = format!("a: &x 1\nb: *x\nc: @\n# {}", "p".repeat(20));
	let refusal = both_orders(&input, limits).expect_err("refused");
	assert_eq!(refusal.0, ALIAS_DOCUMENT_BYTES_EXCEEDED);
}

#[test]
fn p29_an_expansion_refusal_and_a_flow_refusal_in_one_text_are_the_same_in_both_orders() {
	let limits = Limits {
		flow_depth: Some(2),
		expanded_nodes: Some(1),
		..Limits::default()
	};
	let input = "a: &x [1]\nb: [*x, *x, [[[1]]]]\n";
	let refusal = both_orders(input, limits).expect_err("refused");
	assert!(
		refusal.0.starts_with("flow nesting limit exceeded"),
		"{refusal:?}"
	);
}

#[test]
fn p30_a_valid_document_with_an_alias_over_the_size_ceiling_is_refused_in_both_orders() {
	let limits = Limits {
		alias_document_bytes: Some(20),
		..Limits::default()
	};
	let input = format!("a: &x 1\nb: *x\n# {}", "p".repeat(20));
	let refusal = both_orders(&input, limits).expect_err("refused");
	assert_eq!(refusal.0, ALIAS_DOCUMENT_BYTES_EXCEEDED);
}
