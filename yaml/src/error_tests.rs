use super::*;
use serde::de::{Error as _, Unexpected};

fn mark(line: usize, column: usize) -> Mark {
	Mark {
		index: 0,
		line,
		column,
	}
}

fn place(error: &Error) -> Option<(usize, usize)> {
	error.location().map(|l| (l.line(), l.column()))
}

#[test]
fn a_syntax_error_names_the_problem_and_the_context_positions() {
	let error = Error::syntax(
		"did not find expected ',' or ']'",
		mark(1, 1),
		Some(("while parsing a flow sequence", mark(0, 3))),
	);
	assert_eq!(
		error.to_string(),
		"did not find expected ',' or ']' at line 2 column 2, while parsing a flow sequence at line 1 column 4"
	);
	assert_eq!(place(&error), Some((2, 2)));
	assert_eq!(error.kind(), Kind::Syntax);
}

#[test]
fn a_context_at_the_problem_position_is_written_without_it() {
	let error = Error::syntax("p", mark(2, 0), Some(("while c", mark(2, 0))));
	assert_eq!(error.to_string(), "p at line 3 column 1, while c");
}

#[test]
fn a_syntax_error_at_the_first_character_has_a_location_and_no_suffix() {
	let error = Error::syntax("p", mark(0, 0), None);
	assert_eq!(error.to_string(), "p");
	assert_eq!(place(&error), Some((1, 1)));
}

#[test]
fn a_character_error_names_the_offset_and_is_located_at_the_start() {
	let error = Error::character(CONTROL_CHARACTERS, 8);
	assert_eq!(
		error.to_string(),
		"control characters are not allowed at position 8"
	);
	assert_eq!(place(&error), Some((1, 1)));
	assert_eq!(
		Error::character(CONTROL_CHARACTERS, 0).to_string(),
		"control characters are not allowed"
	);
}

#[test]
fn a_serde_message_gets_the_path_and_position_it_is_given() {
	let error = <Error as serde::de::Error>::custom("duplicate entry with key \"image\"");
	assert_eq!(place(&error), None);
	assert_eq!(error.kind(), Kind::Custom);
	let error = error.at(mark(2, 4), || "services.web".to_string());
	assert_eq!(
		error.to_string(),
		"services.web: duplicate entry with key \"image\" at line 3 column 5"
	);
	assert_eq!(place(&error), Some((3, 5)));
	let error = error.at(mark(9, 9), || "other".to_string());
	assert_eq!(place(&error), Some((3, 5)));
}

#[test]
fn a_serde_message_at_the_root_and_at_the_start_is_written_bare() {
	let error = <Error as serde::ser::Error>::custom("duplicate entry with key 1")
		.at(mark(0, 0), || ".".to_string());
	assert_eq!(error.to_string(), "duplicate entry with key 1");
	assert_eq!(place(&error), Some((1, 1)));
}

#[test]
fn fixed_messages_carry_their_kind_and_optional_position() {
	let anchor = Error::value(UNKNOWN_ANCHOR, Some(mark(0, 3)));
	assert_eq!(anchor.to_string(), "unknown anchor at line 1 column 4");
	assert_eq!(anchor.kind(), Kind::Value);
	let second = Error::value(MORE_THAN_ONE_DOCUMENT, None);
	assert_eq!(second.to_string(), MORE_THAN_ONE_DOCUMENT);
	assert_eq!(place(&second), None);
	let depth = Error::limit(RECURSION_LIMIT_EXCEEDED, Some(mark(0, 130)));
	assert_eq!(
		depth.to_string(),
		"recursion limit exceeded at line 1 column 131"
	);
	assert_eq!(depth.kind(), Kind::Limit);
}

#[test]
fn a_position_is_given_only_to_a_serde_message() {
	let error = Error::limit(REPETITION_LIMIT_EXCEEDED, None).at(mark(1, 1), || "a".to_string());
	assert_eq!(error.to_string(), "repetition limit exceeded");
	assert_eq!(place(&error), None);
}

#[test]
fn a_character_error_given_a_path_is_unchanged() {
	let error =
		Error::character(CONTROL_CHARACTERS, 8).at(mark(2, 2), || "services.web".to_string());
	assert_eq!(
		error.to_string(),
		"control characters are not allowed at position 8"
	);
	assert_eq!(place(&error), Some((1, 1)));
}

#[test]
fn a_syntax_error_without_context_names_a_later_position() {
	let error = Error::syntax(
		"p",
		Mark {
			index: 4,
			line: 0,
			column: 2,
		},
		None,
	);
	assert_eq!(error.to_string(), "p at line 1 column 3");
	let location = error.location().expect("location");
	assert_eq!(
		(location.index(), location.line(), location.column()),
		(4, 1, 3)
	);
}

#[test]
fn the_start_mark_is_written_as_a_byte_position() {
	let start = Mark {
		index: 7,
		line: 0,
		column: 0,
	};
	assert_eq!(start.to_string(), "position 7");
}

#[test]
fn the_debug_form_names_the_variant_and_its_fields() {
	assert_eq!(
		format!("{:?}", Error::value(UNKNOWN_ANCHOR, Some(mark(0, 3)))),
		r#"Error(Value { message: "unknown anchor", mark: Some(Mark { index: 0, line: 0, column: 3 }) })"#
	);
	assert_eq!(
		format!("{:?}", Error::message("octal".to_string())),
		r#"Error(Custom { message: "octal", at: None, trail: [], wanted: None, reason: None })"#
	);
}

#[test]
fn a_location_counts_from_one_and_keeps_the_offset() {
	let location = Location::from(Mark {
		index: 7,
		line: 1,
		column: 2,
	});
	assert_eq!(
		(location.index(), location.line(), location.column()),
		(7, 2, 3)
	);
}

#[test]
fn the_path_is_not_built_when_the_error_keeps_no_path() {
	let built = std::cell::Cell::new(false);
	let note = |text: &str| {
		built.set(true);
		text.to_string()
	};
	let kept = Error::value(END_OF_STREAM, None).at(mark(1, 1), || note("unused"));
	assert!(!built.get(), "a value error keeps no path");
	assert_eq!(kept.path(), None);
	let first = Error::message("expected a list".to_string()).at(mark(2, 2), || "a".to_string());
	let second = first.at(mark(3, 3), || note("b"));
	assert!(
		!built.get(),
		"an error with a position keeps its first path only"
	);
	assert_eq!(second.path().as_deref(), Some("a"));
}

#[test]
fn a_long_path_is_cut_to_the_character_bound() {
	let deep = "k.".repeat(400);
	let error = Error::message("expected a list".to_string()).at(mark(1, 1), || deep.clone());
	let path = error.path().expect("the error keeps a path");
	assert_eq!(path.chars().count(), PATH_CHARS_LIMIT + 3);
	assert!(path.ends_with("..."), "{path}");
	assert!(path.starts_with("k.k."), "{path}");
	let short = Error::message("expected a list".to_string()).at(mark(1, 1), || "a.b".to_string());
	assert_eq!(short.path().as_deref(), Some("a.b"));
}

#[test]
fn a_text_value_in_a_message_is_not_shown_by_the_debug_form() {
	let value = crate::value::Value::String("secret-token".to_string());
	let error = crate::from_value::<u32>(value).expect_err("a text is not a u32");
	assert!(!format!("{error:?}").contains("secret-token"), "{error:?}");
}

#[test]
fn each_expectation_kind_is_classified_as_its_own_kind() {
	assert_eq!(Wanted::classify("an integer"), Some(Wanted::Number));
	assert_eq!(Wanted::classify("a sequence"), Some(Wanted::List));
	assert_eq!(Wanted::classify("a map"), Some(Wanted::Mapping));
	assert_eq!(Wanted::classify("a boolean"), Some(Wanted::Boolean));
	assert_eq!(Wanted::classify("a string"), Some(Wanted::Text));
}

#[test]
fn a_path_of_multibyte_characters_is_bounded_by_characters() {
	let whole = "ñ".repeat(PATH_CHARS_LIMIT);
	let kept = Error::message("expected a list".to_string()).at(mark(1, 1), || whole.clone());
	assert_eq!(kept.path().as_deref(), Some(whole.as_str()));
	let longer = "ñ".repeat(PATH_CHARS_LIMIT + 1);
	let cut = Error::message("expected a list".to_string()).at(mark(1, 1), || longer.clone());
	let path = cut.path().expect("the error keeps a path");
	assert_eq!(path, format!("{}...", "ñ".repeat(PATH_CHARS_LIMIT)));
}

#[test]
fn a_struct_expectation_is_a_mapping_and_an_unnamed_one_gives_no_kind() {
	assert_eq!(Wanted::classify("struct Config"), Some(Wanted::Mapping));
	assert_eq!(Wanted::classify("a borrowed string"), None);
}

#[test]
fn within_leaves_a_syntax_error_without_a_path_unchanged() {
	let error = Error::syntax("p", Mark::default(), None).within(Segment::Key("a".to_string()));
	assert_eq!(error.kind(), Kind::Syntax);
	assert_eq!(error.path(), None);
	assert_eq!(error.to_string(), "p");
}

#[test]
fn locate_gives_a_path_the_place_of_its_last_item() {
	let error = Error::custom("m")
		.within(Segment::Index(1))
		.within(Segment::Key("list".to_string()))
		.locate("list:\n  - a\n  - b\n", &[]);
	let location = error.location().expect("location");
	assert_eq!((location.line(), location.column()), (3, 5));
	assert_eq!(error.path().as_deref(), Some("list[1]"));
}

#[test]
fn locate_keeps_the_own_place_of_an_error_that_has_one() {
	let error = Error::custom("m")
		.within(Segment::Key("ports".to_string()))
		.at(
			Mark {
				index: 9,
				line: 2,
				column: 2,
			},
			|| "ports".to_string(),
		)
		.locate("ports: 3\n", &[]);
	let location = error.location().expect("location");
	assert_eq!((location.line(), location.column()), (3, 3));
	assert_eq!(error.path().as_deref(), Some("ports"));
}

#[test]
fn the_root_path_is_not_a_key_path() {
	let error = Error::message("m".to_string()).at(Mark::default(), || ".".to_string());
	assert_eq!(error.path(), None);
}

#[test]
fn an_invalid_type_names_its_kind_and_keeps_the_value_out_of_debug() {
	let error = <Error as serde::de::Error>::invalid_type(Unexpected::Str("secret"), &"u32");
	assert_eq!(error.expected(), Some(Wanted::Number));
	assert_eq!(
		error.to_string(),
		"invalid type: string \"secret\", expected u32"
	);
	assert!(!format!("{error:?}").contains("secret"), "{error:?}");
	assert_eq!(Error::custom("m").expected(), None);
}

#[test]
fn only_a_fixed_refusal_has_a_reason_and_a_serde_message_has_none() {
	assert_eq!(
		Error::message("invalid type: string \"secret\"".to_string()).reason(),
		None
	);
	assert_eq!(
		Error::syntax(CONTROL_CHARACTERS, Mark::default(), None).reason(),
		Some(CONTROL_CHARACTERS)
	);
	assert_eq!(
		Error::value(UNKNOWN_ANCHOR, None).reason(),
		Some(UNKNOWN_ANCHOR)
	);
	assert_eq!(
		Error::limit(RECURSION_LIMIT_EXCEEDED, None).reason(),
		Some(RECURSION_LIMIT_EXCEEDED)
	);
	assert_eq!(
		Error::character(CONTROL_CHARACTERS, 8).reason(),
		Some(CONTROL_CHARACTERS)
	);
}

#[test]
fn a_trail_longer_than_the_limit_is_cut_and_marked_with_dots() {
	let mut error = Error::custom("m");
	for _ in 0..400 {
		error = error.within(Segment::Key("k".to_string()));
	}
	let path = error.path().expect("a path");
	assert_eq!(path.chars().count(), PATH_CHARS_LIMIT + 3);
	assert!(path.ends_with("..."), "{path}");
}

#[test]
fn a_trail_is_written_with_dots_brackets_and_a_question_mark_for_an_unknown_key() {
	let error = Error::custom("m")
		.within(Segment::Index(1))
		.within(Segment::Key("ports".to_string()))
		.within(Segment::Key("services".to_string()));
	assert_eq!(error.path().as_deref(), Some("services.ports[1]"));
	let error = Error::custom("m")
		.within(Segment::Unknown)
		.within(Segment::Key("services".to_string()));
	assert_eq!(error.path().as_deref(), Some("services.?"));
}
