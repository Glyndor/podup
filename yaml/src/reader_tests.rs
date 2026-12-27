use super::*;

/// Consume the whole input, or the first refusal.
fn read_all(input: &str) -> Result<Mark, Error> {
	let mut reader = Reader::new(input);
	loop {
		reader.require(2)?;
		match reader.peek(0) {
			None => return Ok(reader.mark()),
			Some(c) if is_break(c) => reader.skip_line(),
			Some(_) => reader.skip(),
		}
	}
}

fn refusal(input: &str) -> (String, usize, usize) {
	let error = read_all(input).expect_err("refused");
	let location = error.location().expect("location");
	(error.to_string(), location.line(), location.column())
}

fn at(reader: &Reader<'_>) -> (usize, usize, usize) {
	let mark = reader.mark();
	(mark.index, mark.line, mark.column)
}

#[test]
fn every_control_character_is_refused() {
	let controls = (0..=0x9f)
		.filter_map(char::from_u32)
		.filter(|c| !matches!(*c, '\t' | '\n' | '\r' | ' '..='~' | '\u{85}'))
		.chain(['\u{fffe}', '\u{ffff}']);
	let mut count = 0;
	for c in controls {
		assert!(!is_printable(c), "{c:?}");
		assert_eq!(
			refusal(&format!("a{c}")),
			(
				"control characters are not allowed at line 1 column 2".to_string(),
				1,
				2
			),
			"{c:?}"
		);
		count += 1;
	}
	// 29 of C0, DEL, 31 of C1, and two noncharacters.
	assert_eq!(count, 63);
}

#[test]
fn the_edges_of_the_accepted_ranges_are_accepted() {
	for c in [
		'\t',
		'\n',
		'\r',
		' ',
		'~',
		'\u{85}',
		'\u{a0}',
		'\u{d7ff}',
		'\u{e000}',
		'\u{feff}',
		'\u{fffd}',
		'\u{10000}',
		'\u{10ffff}',
	] {
		assert!(is_printable(c), "{c:?}");
		assert!(read_all(&format!("a{c}b")).is_ok(), "{c:?}");
	}
}

#[test]
fn a_refused_character_is_reported_where_it_is() {
	for (input, line, column) in [
		("\u{1}", 1, 1),
		("a: 1\nb: \u{1}\n", 2, 4),
		("a: 1\r\nb: \u{7f}\r\n", 2, 4),
		("\u{e9}: \u{1}", 1, 4),
		("a\u{2028}b\u{0}", 2, 2),
		("# c \u{1}\n", 1, 5),
	] {
		let (_, found_line, found_column) = refusal(input);
		assert_eq!((found_line, found_column), (line, column), "{input:?}");
	}
}

#[test]
fn a_refused_first_character_has_a_message_without_position() {
	assert_eq!(
		refusal("\u{1}"),
		("control characters are not allowed".to_string(), 1, 1)
	);
}

#[test]
fn characters_are_validated_only_when_asked_for() {
	let mut reader = Reader::new("a\u{1}");
	assert!(reader.require(1).is_ok());
	assert!(reader.require(2).is_err());
}

#[test]
fn marks_count_bytes_lines_and_characters() {
	let mut reader = Reader::new("\u{e9}\r\nb\u{85}c\u{2028}d");
	reader.require(10).expect("valid");
	assert_eq!(at(&reader), (0, 0, 0));
	reader.skip();
	assert_eq!(at(&reader), (2, 0, 1));
	reader.skip_line();
	assert_eq!(at(&reader), (4, 1, 0));
	reader.skip();
	reader.skip_line();
	assert_eq!(at(&reader), (7, 2, 0));
	reader.skip();
	reader.skip_line();
	assert_eq!(at(&reader), (11, 3, 0));
	assert_eq!(reader.peek(0), Some('d'));
	assert_eq!(reader.peek(1), None);
	reader.skip();
	assert_eq!(reader.peek(0), None);
	reader.skip();
	reader.skip_line();
	assert_eq!(at(&reader), (12, 3, 1));
}

#[test]
fn peek_does_not_hand_out_a_character_before_require_checks_it() {
	let mut reader = Reader::new("a\u{1}");
	reader.require(1).expect("valid");
	assert_eq!(reader.peek(0), Some('a'));
	assert_eq!(reader.peek(1), None);
	let error = reader.require(2).expect_err("refused");
	assert_eq!(
		error.to_string(),
		"control characters are not allowed at line 1 column 2"
	);
	let location = error.location().expect("location");
	assert_eq!((location.line(), location.column()), (1, 2));
}

#[test]
fn skip_over_a_line_break_moves_to_the_next_line() {
	let mut reader = Reader::new("\n");
	reader.require(1).expect("valid");
	reader.skip();
	assert_eq!(at(&reader), (1, 1, 0));

	let mut reader = Reader::new("\r\n");
	reader.require(2).expect("valid");
	reader.skip();
	assert_eq!(at(&reader), (2, 1, 0));
}

/// A policy that validates one character per step, so a CR LF pair can be
/// validated one half at a time, as a block edge can split it.
struct OneByte;

impl Policy for OneByte {
	fn check_characters(rest: &str, at: Mark) -> Result<(Mark, usize), Error> {
		let Some(c) = rest.chars().next() else {
			return Ok((at, 0));
		};
		if !is_printable(c) {
			return Err(Error::syntax(crate::error::CONTROL_CHARACTERS, at, None));
		}
		let mut end = at;
		let one = rest.get(..c.len_utf8()).unwrap_or_default();
		let characters = step(&mut end, one);
		Ok((end, characters))
	}

	fn integer(text: &str) -> Option<crate::resolve::Integer> {
		<Shipped as Policy>::integer(text)
	}

	// None of the tests that use this policy reaches a byte order mark.
	fn byte_order_mark(_at: Mark) -> Result<usize, Error> {
		Ok(0)
	}

	fn anchor_id(names: usize, definitions: usize) -> usize {
		<Shipped as Policy>::anchor_id(names, definitions)
	}
}

#[test]
fn a_crlf_validated_one_character_at_a_time_is_refused_at_the_right_mark() {
	let mut reader = Reader::with_policy::<OneByte>("\r\n\u{1}");
	reader.require(1).expect("valid");
	reader.skip();
	let error = reader.require(1).expect_err("refused");
	assert_eq!(
		error.to_string(),
		"control characters are not allowed at line 2 column 1"
	);
	let location = error.location().expect("location");
	assert_eq!(
		(location.index(), location.line(), location.column()),
		(2, 2, 1)
	);
}

#[test]
fn a_crlf_validated_one_character_at_a_time_is_one_break() {
	let mut reader = Reader::with_policy::<OneByte>("\r\n");
	reader.require(1).expect("valid");
	reader.skip();
	reader.require(1).expect("valid");
	reader.skip();
	assert_eq!(at(&reader), (2, 1, 0));

	let mut reader = Reader::with_policy::<OneByte>("\r\nx");
	reader.require(1).expect("valid");
	reader.skip();
	reader.require(1).expect("valid");
	assert_eq!(reader.peek(0), Some('x'));
	assert_eq!(at(&reader), (2, 1, 0));
}

#[test]
fn a_lone_carriage_return_moves_to_the_next_line() {
	let mut reader = Reader::new("\r");
	reader.require(1).expect("valid");
	reader.skip();
	assert_eq!(at(&reader), (1, 1, 0));
}

#[test]
fn a_crlf_refused_after_a_break_names_the_next_line() {
	let mut reader = Reader::new("\r\n\u{1}");
	reader.require(1).expect("valid");
	reader.skip();
	let error = reader.require(1).expect_err("refused");
	assert_eq!(
		error.to_string(),
		"control characters are not allowed at line 2 column 1"
	);
}

#[test]
fn rest_is_the_validated_part_only() {
	let mut reader = Reader::new("a\u{1}b");
	reader.require(1).expect("valid");
	assert_eq!(reader.rest(), "a");
}

#[test]
fn skip_with_nothing_checked_does_not_move() {
	let mut reader = Reader::new("a");
	reader.skip();
	assert_eq!(at(&reader), (0, 0, 0));
}

#[test]
fn a_lone_carriage_return_is_one_line_break() {
	let mut reader = Reader::new("a\r");
	reader.require(2).expect("valid");
	reader.skip();
	reader.skip_line();
	assert_eq!(at(&reader), (2, 1, 0));
}

#[test]
fn skip_line_leaves_a_character_that_is_not_a_break() {
	let mut reader = Reader::new("a");
	reader.require(1).expect("valid");
	reader.skip_line();
	assert_eq!(at(&reader), (0, 0, 0));
}

/// Require one character and consume it, `n` times.
fn consume(reader: &mut Reader<'_>, n: usize) {
	for _ in 0..n {
		reader.require(1).expect("valid");
		reader.skip();
	}
}

#[test]
fn a_byte_order_mark_at_the_start_is_stepped_over() {
	let mut reader = Reader::new("\u{feff}a");
	reader.require(1).expect("valid");
	reader.skip_byte_order_mark().expect("valid");
	// 0:0:3 as line:column:index.
	assert_eq!(at(&reader), (3, 0, 0));
	reader.require(1).expect("valid");
	assert_eq!(reader.peek(0), Some('a'));
}

#[test]
fn a_byte_order_mark_at_the_start_leaves_the_mark_at_column_zero() {
	let mut reader = Reader::new("\u{feff}a");
	reader.require(1).expect("valid");
	assert!(reader.skip_byte_order_mark().is_ok());
	// 0:0:3 as line:column:index: the shipped policy takes no column for it.
	assert_eq!(at(&reader), (3, 0, 0));
}

#[test]
fn legacy_counts_the_byte_order_mark_as_a_column() {
	let mut reader = Reader::with_policy::<crate::legacy::Legacy>("\u{feff}a");
	reader.require(1).expect("valid");
	reader.skip_byte_order_mark().expect("valid");
	// 0:1:3 as line:column:index.
	assert_eq!(at(&reader), (3, 0, 1));
}

#[test]
fn a_legacy_reader_starts_at_the_origin_before_any_operation() {
	let reader = Reader::with_policy::<crate::legacy::Legacy>("\u{feff}a");
	// 0:0:0 as line:column:index.
	assert_eq!(at(&reader), (0, 0, 0));
}

#[test]
fn a_byte_order_mark_after_a_character_is_kept() {
	let mut reader = Reader::new("a\u{feff}");
	consume(&mut reader, 1);
	reader.require(1).expect("valid");
	reader.skip_byte_order_mark().expect("valid");
	// 0:1:1 as line:column:index.
	assert_eq!(at(&reader), (1, 0, 1));
}

#[test]
fn no_byte_order_mark_leaves_the_reader_in_place() {
	let mut reader = Reader::new("a");
	reader.require(1).expect("valid");
	reader.skip_byte_order_mark().expect("valid");
	// 0:0:0 as line:column:index.
	assert_eq!(at(&reader), (0, 0, 0));
	let mut empty = Reader::new("");
	empty.skip_byte_order_mark().expect("valid");
	assert_eq!(at(&empty), (0, 0, 0));
}

#[test]
fn a_byte_order_mark_is_stepped_over_only_when_it_is_validated() {
	let mut reader = Reader::new("\u{feff}");
	reader.skip_byte_order_mark().expect("valid");
	// 0:0:0 as line:column:index.
	assert_eq!(at(&reader), (0, 0, 0));
}

#[test]
fn a_second_byte_order_mark_is_refused_by_shipped_and_stepped_over_by_legacy() {
	let mut shipped = Reader::new("\u{feff}\u{feff}x");
	shipped.require(1).expect("valid");
	shipped
		.skip_byte_order_mark()
		.expect("the first mark is at the start");
	shipped.require(1).expect("valid");
	let error = shipped
		.skip_byte_order_mark()
		.expect_err("a second mark is refused");
	// 0:0:3 as line:column:index. The mark is at column zero of line one, so the
	// message gives no position of its own; the location is line 1, column 1.
	assert_eq!(at(&shipped), (3, 0, 0));
	assert_eq!(
		error.to_string(),
		"a byte order mark is only allowed at the start of the file"
	);
	let location = error.location().expect("location");
	assert_eq!(
		(location.index(), location.line(), location.column()),
		(3, 1, 1)
	);

	let mut legacy = Reader::with_policy::<crate::legacy::Legacy>("\u{feff}\u{feff}x");
	legacy.require(1).expect("valid");
	legacy.skip_byte_order_mark().expect("valid");
	legacy.require(1).expect("valid");
	legacy
		.skip_byte_order_mark()
		.expect("the library in use steps over it");
	// 0:1:3 as line:column:index.
	assert_eq!(at(&legacy), (3, 0, 1));
}

#[test]
fn a_byte_order_mark_after_a_line_break_is_refused_by_shipped_and_counted_by_legacy() {
	let mut shipped = Reader::new("x\n\u{feff}y");
	consume(&mut shipped, 2);
	shipped.require(1).expect("valid");
	let error = shipped
		.skip_byte_order_mark()
		.expect_err("a mark that opens a line is refused");
	// 1:0:2 as line:column:index: the reader has not moved.
	assert_eq!(at(&shipped), (2, 1, 0));
	assert_eq!(
		error.to_string(),
		"a byte order mark is only allowed at the start of the file at line 2 column 1"
	);
	let location = error.location().expect("location");
	assert_eq!(
		(location.index(), location.line(), location.column()),
		(2, 2, 1)
	);

	let mut legacy = Reader::with_policy::<crate::legacy::Legacy>("x\n\u{feff}y");
	consume(&mut legacy, 2);
	legacy.require(1).expect("valid");
	legacy
		.skip_byte_order_mark()
		.expect("the library in use steps over it");
	// 1:1:5 as line:column:index.
	assert_eq!(at(&legacy), (5, 1, 1));
}

#[test]
fn a_refused_byte_order_mark_leaves_the_reader_before_it() {
	let mut reader = Reader::new("x\n\u{feff}y");
	consume(&mut reader, 2);
	reader.require(1).expect("valid");
	assert!(reader.skip_byte_order_mark().is_err());
	// 1:0:2 as line:column:index: a caller that ignores the error still sees the mark.
	assert_eq!(at(&reader), (2, 1, 0));
	assert_eq!(reader.peek(0), Some('\u{feff}'));
}

#[test]
fn finish_last_line_on_an_empty_input_does_nothing() {
	let mut reader = Reader::new("");
	reader.finish_last_line();
	// 0:0:0 as line:column:index.
	assert_eq!(at(&reader), (0, 0, 0));
}

#[test]
fn finish_last_line_closes_a_line_without_a_break() {
	let mut reader = Reader::new("ab");
	consume(&mut reader, 2);
	reader.finish_last_line();
	// 1:0:2 as line:column:index.
	assert_eq!(at(&reader), (2, 1, 0));
}

#[test]
fn finish_last_line_after_a_line_break_does_nothing() {
	let mut reader = Reader::new("a\n");
	consume(&mut reader, 2);
	reader.finish_last_line();
	// 1:0:2 as line:column:index.
	assert_eq!(at(&reader), (2, 1, 0));
}

#[test]
fn finish_last_line_twice_counts_one_line() {
	let mut reader = Reader::new("a");
	consume(&mut reader, 1);
	reader.finish_last_line();
	reader.finish_last_line();
	// 1:0:1 as line:column:index.
	assert_eq!(at(&reader), (1, 1, 0));
}

#[test]
fn finish_last_line_counts_a_multibyte_character_by_its_bytes() {
	let mut reader = Reader::new("\u{e9}");
	consume(&mut reader, 1);
	reader.finish_last_line();
	// 1:0:2 as line:column:index.
	assert_eq!(at(&reader), (2, 1, 0));
}

#[test]
fn finish_last_line_after_a_crlf_pair_does_nothing() {
	let mut reader = Reader::new("\r\n");
	reader.require(2).expect("valid");
	reader.skip_line();
	reader.finish_last_line();
	// 1:0:2 as line:column:index.
	assert_eq!(at(&reader), (2, 1, 0));
}

/// The marks after each of five steps of `require(1)` and `skip`, recorded
/// from the reader before `cr_awaits_lf` read bytes instead of slicing.
#[test]
fn require_one_at_a_time_gives_the_same_marks_around_a_crlf_pair() {
	type Marks = [(usize, usize, usize); 5];
	let rows: &[(&str, Marks)] = &[
		(
			"\r\n",
			[(2, 1, 0), (2, 1, 0), (2, 1, 0), (2, 1, 0), (2, 1, 0)],
		),
		(
			"a\r\n",
			[(1, 0, 1), (3, 1, 0), (3, 1, 0), (3, 1, 0), (3, 1, 0)],
		),
		(
			"\r",
			[(1, 1, 0), (1, 1, 0), (1, 1, 0), (1, 1, 0), (1, 1, 0)],
		),
		(
			"\r\r\n",
			[(1, 1, 0), (3, 2, 0), (3, 2, 0), (3, 2, 0), (3, 2, 0)],
		),
		(
			"\n\r\n",
			[(1, 1, 0), (3, 2, 0), (3, 2, 0), (3, 2, 0), (3, 2, 0)],
		),
		(
			"\r\na",
			[(2, 1, 0), (3, 1, 1), (3, 1, 1), (3, 1, 1), (3, 1, 1)],
		),
		(
			"\u{e9}\r\n",
			[(2, 0, 1), (4, 1, 0), (4, 1, 0), (4, 1, 0), (4, 1, 0)],
		),
	];
	for (input, expected) in rows {
		let mut reader = Reader::new(input);
		let mut marks = [(0, 0, 0); 5];
		for mark in &mut marks {
			reader.require(1).expect("valid");
			reader.skip();
			*mark = at(&reader);
		}
		assert_eq!(&marks, expected, "{input:?}");
	}
}

/// Walk `input` with `skip`, and check at each character that `peek` gives the
/// characters `chars()` gives, 0, 1 and 3 places ahead, and nothing past the end.
fn walk_agrees_with_chars(input: &str) {
	let chars: Vec<char> = input.chars().collect();
	let mut reader = Reader::new(input);
	let mut at = 0_usize;
	while let Some(&c) = chars.get(at) {
		reader.require(4).expect("valid");
		for ahead in [0, 1, 3] {
			assert_eq!(
				reader.peek(ahead),
				chars.get(at + ahead).copied(),
				"{input:?} at character {at}, {ahead} ahead"
			);
		}
		let pair = c == '\r' && chars.get(at + 1) == Some(&'\n');
		reader.skip();
		at += if pair { 2 } else { 1 };
	}
	reader.require(4).expect("valid");
	let past_the_end = (reader.peek(0), reader.peek(3));
	assert_eq!(past_the_end, (None, None), "{input:?} at its end");
}

#[test]
fn peek_and_skip_agree_with_the_characters_of_runs_and_other_widths() {
	walk_agrees_with_chars("");
	walk_agrees_with_chars("abcdef a\tb c\tab\u{e9}cd ab\u{20ac}cd ab\u{1f600}cd");
	walk_agrees_with_chars("ab\r\ncd ab\rcd ab\u{85}cd ab\u{2028}cd ab\u{2029}\r\n");
}

#[test]
fn a_control_character_after_a_run_is_refused_at_its_own_place() {
	for run in [1_usize, 2, 5_000] {
		let column = run + 1;
		let input = format!("{}\u{1}", "a".repeat(run));
		let message = format!("control characters are not allowed at line 1 column {column}");
		assert_eq!(
			refusal(&input),
			(message, 1, column),
			"after a run of {run}"
		);
	}
}

#[test]
fn a_tab_inside_a_run_counts_one_column() {
	let mut reader = Reader::new("a\tb\u{1}");
	reader.require(3).expect("valid");
	(0..3).for_each(|_| reader.skip());
	assert_eq!(at(&reader), (3, 0, 3));
	let message = "control characters are not allowed at line 1 column 4".to_string();
	assert_eq!(refusal("a\tb\u{1}"), (message, 1, 4));
}
