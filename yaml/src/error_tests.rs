use super::*;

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
	let error = error.at(mark(2, 4), "services.web");
	assert_eq!(
		error.to_string(),
		"services.web: duplicate entry with key \"image\" at line 3 column 5"
	);
	assert_eq!(place(&error), Some((3, 5)));
	let error = error.at(mark(9, 9), "other");
	assert_eq!(place(&error), Some((3, 5)));
}

#[test]
fn a_serde_message_at_the_root_and_at_the_start_is_written_bare() {
	let error =
		<Error as serde::ser::Error>::custom("duplicate entry with key 1").at(mark(0, 0), ".");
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
	let error = Error::limit(REPETITION_LIMIT_EXCEEDED, None).at(mark(1, 1), "a");
	assert_eq!(error.to_string(), "repetition limit exceeded");
	assert_eq!(place(&error), None);
}

#[test]
fn a_character_error_given_a_path_is_unchanged() {
	let error = Error::character(CONTROL_CHARACTERS, 8).at(mark(2, 2), "services.web");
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
		r#"Error(Custom { message: "octal", at: None })"#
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
