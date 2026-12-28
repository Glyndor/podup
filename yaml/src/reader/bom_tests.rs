use super::tests::{at, consume};
use super::*;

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
	// (index, line, column): the mark is stepped over, column stays at zero.
	assert_eq!(at(&reader), (3, 0, 0));
}

#[test]
fn two_marks_at_the_start_are_refused_by_one_skip_call() {
	// The scanner calls the skip once per token; the second mark directly after
	// the first must be judged by that one call, not left to the plain scalar.
	let mut shipped = Reader::new("\u{feff}\u{feff}x");
	shipped.require(1).expect("valid");
	let error = shipped
		.skip_byte_order_mark()
		.expect_err("the second mark is refused by the same call");
	assert_eq!(
		error.to_string(),
		"a byte order mark is only allowed at the start of the file"
	);
	let location = error.location().expect("location");
	assert_eq!(
		(location.index(), location.line(), location.column()),
		(3, 1, 1)
	);
}

#[test]
fn a_second_byte_order_mark_is_refused_by_shipped_and_stepped_over_by_legacy() {
	let mut shipped = Reader::new("\u{feff}\u{feff}x");
	shipped.require(1).expect("valid");
	// One call judges both marks: the first is at the start and is stepped over,
	// the second is refused by the same call.
	let error = shipped
		.skip_byte_order_mark()
		.expect_err("a second mark is refused");
	// (index, line, column): the reader stops at the refused mark, after the first.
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
fn a_byte_order_mark_after_a_crlf_line_break_is_refused_at_line_2_column_1_with_the_reason() {
	let mut shipped = Reader::new("x\r\n\u{feff}y");
	consume(&mut shipped, 1);
	shipped.require(2).expect("valid");
	shipped.skip_line();
	shipped.require(1).expect("valid");
	let error = shipped
		.skip_byte_order_mark()
		.expect_err("a mark that opens line 2 is refused");
	// 1:0:3 as line:column:index: the CR LF pair is one break, and the reader has not moved.
	assert_eq!(at(&shipped), (3, 1, 0));
	assert_eq!(
		error.to_string(),
		"a byte order mark is only allowed at the start of the file at line 2 column 1"
	);
	let location = error.location().expect("location");
	assert_eq!(
		(location.index(), location.line(), location.column()),
		(3, 2, 1)
	);
}

#[test]
fn a_byte_order_mark_with_letters_after_it_is_stepped_over_and_the_letters_are_kept() {
	let mut reader = Reader::new("\u{feff}ab");
	reader.require(3).expect("valid");
	reader.skip_byte_order_mark().expect("valid");
	// 0:0:3 as line:column:index.
	assert_eq!(at(&reader), (3, 0, 0));
	assert_eq!(reader.peek(0), Some('a'));
	assert_eq!(reader.peek(1), Some('b'));
}

#[test]
fn a_byte_order_mark_after_a_lone_cr_is_refused_at_line_2_column_1_and_the_reader_stays() {
	let mut reader = Reader::new("x\r\u{feff}y");
	consume(&mut reader, 1);
	reader.require(1).expect("valid");
	reader.skip_line();
	reader.require(1).expect("valid");
	let error = reader
		.skip_byte_order_mark()
		.expect_err("a mark that opens line 2 is refused");
	// 1:0:2 as line:column:index: the lone CR is one break, and the reader has not moved.
	assert_eq!(at(&reader), (2, 1, 0));
	assert_eq!(
		error.to_string(),
		"a byte order mark is only allowed at the start of the file at line 2 column 1"
	);
	let location = error.location().expect("location");
	assert_eq!(
		(location.index(), location.line(), location.column()),
		(2, 2, 1)
	);
}

#[test]
fn a_control_character_after_a_byte_order_mark_is_refused_at_index_3_line_1_column_1() {
	let mut reader = Reader::new("\u{feff}\u{1}");
	reader.require(1).expect("valid");
	let error = reader
		.skip_byte_order_mark()
		.expect_err("the control character is refused");
	assert!(
		error.to_string().contains(crate::error::CONTROL_CHARACTERS),
		"{error}"
	);
	let location = error.location().expect("location");
	assert_eq!(
		(location.index(), location.line(), location.column()),
		(3, 1, 1)
	);
}

#[test]
fn a_control_character_without_a_prior_require_is_refused_not_accepted() {
	let mut reader = Reader::new("\u{1}");
	let error = reader
		.skip_byte_order_mark()
		.expect_err("the control character is refused, not accepted");
	assert!(
		error.to_string().contains(crate::error::CONTROL_CHARACTERS),
		"{error}"
	);
}

#[test]
fn a_validated_cursor_past_a_line_break_keeps_its_column_when_a_mark_is_skipped_before_it() {
	// The validated text already went past the LF, onto line 2, before the mark is skipped.
	let mut reader = Reader::new("\u{feff}\na\u{1}");
	reader.require(3).expect("valid");
	reader.skip_byte_order_mark().expect("valid");
	reader.skip_line();
	reader.require(1).expect("valid");
	reader.skip();
	let error = reader
		.require(1)
		.expect_err("the control character on line 2 is refused");
	assert!(
		error.to_string().contains(crate::error::CONTROL_CHARACTERS),
		"{error}"
	);
	// The control character is the second character of line 2: byte 5, column 2.
	let location = error.location().expect("location");
	assert_eq!(
		(location.index(), location.line(), location.column()),
		(5, 2, 2)
	);
}
