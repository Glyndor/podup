use super::*;

/// The analysis of a text that allows every style, block literal included.
const OPEN: Analysis = Analysis {
	multiline: false,
	plain_allowed: true,
	single_quoted_allowed: true,
	block_allowed: true,
};

fn allows(multiline: bool, plain: bool, single: bool, block: bool) -> Analysis {
	Analysis {
		multiline,
		plain_allowed: plain,
		single_quoted_allowed: single,
		block_allowed: block,
	}
}

/// The first character of what the old library writes for a root string.
fn old_first(value: &str) -> char {
	yaml_serde::to_string(value)
		.expect("the old library writes the string")
		.chars()
		.next()
		.expect("the old output is not empty")
}

/// The style of a root string, decided the way the serializer asks for it.
fn root_style(value: &str) -> Style {
	let requested = if value.contains('\n') {
		Style::Literal
	} else {
		Style::Any
	};
	select_style(requested, analyze(value), value.is_empty(), false)
}

#[test]
fn the_empty_string_allows_plain_and_single() {
	assert_eq!(analyze(""), allows(false, true, true, false));
}

#[test]
fn ordinary_text_allows_every_style() {
	for value in [
		"a", "a:b", "a#b", "-a", "?a", ":a", "a,", "a[", "x---", "é", "\u{a0}x",
	] {
		assert_eq!(analyze(value), OPEN, "{value:?}");
	}
}

#[test]
fn indicators_forbid_plain() {
	for value in [
		"a: b", "a:", "a #b", "- a", "-", "? a", ":", "#a", ",a", "[a", "'a", "---", "...x",
	] {
		assert_eq!(
			analyze(value),
			allows(false, false, true, true),
			"{value:?}"
		);
	}
}

#[test]
fn outer_spaces_forbid_plain_and_the_trailing_one_blocks() {
	assert_eq!(analyze(" a"), allows(false, false, true, true));
	assert_eq!(analyze("a "), allows(false, false, true, false));
}

#[test]
fn unwritable_characters_leave_only_double_quotes() {
	for value in ["a\tb", "\u{1}", "\u{feff}"] {
		assert_eq!(
			analyze(value),
			allows(false, false, false, false),
			"{value:?}"
		);
	}
	for value in ["a\rb", "\u{85}"] {
		assert_eq!(
			analyze(value),
			allows(true, false, false, false),
			"{value:?}"
		);
	}
}

#[test]
fn breaks_forbid_plain() {
	for value in ["a\nb", "a\nb\n", "\n", "\na", "a\u{2028}b"] {
		assert_eq!(analyze(value), allows(true, false, true, true), "{value:?}");
	}
}

#[test]
fn a_space_before_a_break_leaves_only_double_quotes() {
	assert_eq!(analyze("a \nb"), allows(true, false, false, false));
	assert_eq!(analyze(" \na"), allows(true, false, false, false));
}

#[test]
fn a_break_before_a_space_forbids_single_quotes() {
	assert_eq!(analyze("a\n b"), allows(true, false, false, true));
}

#[test]
fn writable_characters_are_those_of_the_table() {
	for c in [
		'\t', '\r', '\u{7f}', '\u{9f}', '\u{feff}', '\u{fffe}', '\u{ffff}',
	] {
		assert!(!is_writable(c), "{c:?} must not be writable");
	}
	for c in [
		'\n',
		' ',
		'~',
		'\u{a0}',
		'\u{d7ff}',
		'\u{e000}',
		'\u{fffd}',
		'\u{10000}',
		'\u{2028}',
	] {
		assert!(is_writable(c), "{c:?} must be writable");
	}
}

#[test]
fn the_style_is_narrowed_as_libyaml_does() {
	let plain_ok = allows(false, true, true, true);
	let no_plain = allows(false, false, true, true);
	let no_single = allows(false, false, false, true);
	let no_block = allows(false, true, true, false);
	let multiline = allows(true, true, true, true);

	assert_eq!(
		select_style(Style::Any, plain_ok, false, false),
		Style::Plain
	);
	assert_eq!(
		select_style(Style::Any, no_plain, false, false),
		Style::SingleQuoted
	);
	assert_eq!(
		select_style(Style::Any, no_single, false, false),
		Style::DoubleQuoted
	);
	assert_eq!(
		select_style(Style::SingleQuoted, no_single, false, false),
		Style::DoubleQuoted
	);
	assert_eq!(
		select_style(Style::Plain, plain_ok, true, true),
		Style::SingleQuoted
	);
	assert_eq!(
		select_style(Style::Plain, plain_ok, true, false),
		Style::Plain
	);
	assert_eq!(
		select_style(Style::Literal, no_block, false, false),
		Style::DoubleQuoted
	);
	assert_eq!(
		select_style(Style::Literal, plain_ok, false, true),
		Style::DoubleQuoted
	);
	assert_eq!(
		select_style(Style::Literal, plain_ok, false, false),
		Style::Literal
	);
	assert_eq!(
		select_style(Style::Any, multiline, false, true),
		Style::DoubleQuoted
	);
	assert_eq!(
		select_style(Style::SingleQuoted, multiline, false, true),
		Style::DoubleQuoted
	);
}

#[test]
fn root_strings_are_quoted_as_the_old_library_quotes_them() {
	let values = [
		"a",
		"a: b",
		"a:b",
		"- a",
		"? a",
		"x---",
		"---",
		" a",
		"a ",
		"a\tb",
		"a\rb",
		"a\u{2028}b",
		"a\u{85}b",
		"é",
		"\u{1}",
		"\u{feff}",
		"a\nb",
		"a \nb",
		"a\n b",
		"\na",
		"a\n\n",
	];
	for value in values {
		let style = root_style(value);
		let first = old_first(value);
		match style {
			Style::DoubleQuoted => assert_eq!(first, '"', "{value:?} as {style:?}"),
			Style::SingleQuoted => assert_eq!(first, '\'', "{value:?} as {style:?}"),
			Style::Literal => assert_eq!(first, '|', "{value:?} as {style:?}"),
			Style::Any | Style::Plain => assert!(
				!matches!(first, '"' | '\'' | '|'),
				"{value:?} as {style:?} starts with {first:?}"
			),
		}
	}
}

#[test]
fn short_strings_are_quoted_as_the_old_library_quotes_them() {
	let pieces = [
		"a", " ", "\n", ":", "#", "-", "?", ",", "[", "'", "\"", "\t", "\r", "\u{2028}", "\u{85}",
		"é", "\u{feff}", ".",
	];
	let mut values = Vec::new();
	for a in pieces {
		values.push(a.to_string());
		for b in pieces {
			values.push(format!("{a}{b}"));
			for c in pieces {
				values.push(format!("{a}{b}{c}"));
			}
		}
	}
	for value in &values {
		let style = root_style(value);
		let first = old_first(value);
		match style {
			Style::DoubleQuoted => assert_eq!(first, '"', "{value:?} as {style:?}"),
			Style::SingleQuoted => assert_eq!(first, '\'', "{value:?} as {style:?}"),
			Style::Literal => assert_eq!(first, '|', "{value:?} as {style:?}"),
			Style::Any | Style::Plain => assert!(
				!matches!(first, '"' | '\'' | '|'),
				"{value:?} as {style:?} starts with {first:?}"
			),
		}
	}
}

#[test]
fn a_style_asked_for_by_name_is_kept() {
	let allowed = Analysis {
		multiline: false,
		plain_allowed: true,
		single_quoted_allowed: true,
		block_allowed: true,
	};
	assert_eq!(
		select_style(Style::DoubleQuoted, allowed, false, false),
		Style::DoubleQuoted
	);
}
