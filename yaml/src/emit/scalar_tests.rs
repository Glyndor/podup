use super::*;
use crate::emit::analyze::{analyze, select_style, Style};

/// The layout of a scalar that is the whole document.
fn root(value: &str, requested: Style) -> String {
	let mut writer = Writer::new();
	let style = select_style(requested, analyze(value), value.is_empty(), false);
	let previous = writer.increase_indent(true, false);
	match style {
		Style::Literal => writer.write_literal(value),
		Style::SingleQuoted => writer.write_single_quoted(value),
		Style::DoubleQuoted => writer.write_double_quoted(value),
		Style::Plain | Style::Any => writer.write_plain(value),
	}
	writer.indent = previous;
	writer.write_indent();
	writer.out
}

/// The same root scalar, after a tag.
fn tagged_root(tag: &str, value: &str) -> String {
	let mut writer = Writer::new();
	writer.write_tag(tag);
	let style = select_style(Style::Any, analyze(value), value.is_empty(), false);
	let previous = writer.increase_indent(true, false);
	match style {
		Style::Literal => writer.write_literal(value),
		Style::SingleQuoted => writer.write_single_quoted(value),
		Style::DoubleQuoted => writer.write_double_quoted(value),
		Style::Plain | Style::Any => writer.write_plain(value),
	}
	writer.indent = previous;
	writer.write_indent();
	writer.out
}

/// What the old library writes for a root string.
fn old(value: &str) -> String {
	yaml_serde::to_string(value).expect("the old library writes the string")
}

#[test]
fn typed_spellings_are_single_quoted() {
	for value in ["", "true", "null", "12", "0b101", "1.10"] {
		assert_eq!(
			root(value, Style::SingleQuoted),
			old(value),
			"the input {value:?}"
		);
	}
}

#[test]
fn long_lines_are_not_folded() {
	let long_x = "x".repeat(200);
	let long_words = "word ".repeat(40);
	for value in ["a", "é", "\u{a0}x", long_x.as_str(), long_words.as_str()] {
		assert_eq!(root(value, Style::Any), old(value), "the input {value:?}");
	}
}

#[test]
fn single_quoted_text_is_written_as_the_old_library_writes_it() {
	for value in [
		"a: b",
		"'a",
		"a\u{2028}b",
		"a\u{2029}\u{2028}b",
		"\u{2028}a",
		"a\u{2028}",
	] {
		assert_eq!(root(value, Style::Any), old(value), "the input {value:?}");
	}
}

#[test]
fn literal_blocks_carry_the_hints_of_the_old_library() {
	for value in [
		"a\nb",
		"a\nb\n",
		"a\n\n",
		"\n",
		"\na",
		"a\n b",
		"\n\n",
		"a\u{2028}\n",
		"a\n\u{2028}",
		" a\nb",
	] {
		assert_eq!(
			root(value, Style::Literal),
			old(value),
			"the input {value:?}"
		);
	}
}

#[test]
fn every_control_character_is_escaped_as_the_old_library_escapes_it() {
	let mut chars: Vec<char> = (0..=0xA0u32).filter_map(char::from_u32).collect();
	chars.extend([
		'\u{d7ff}',
		'\u{e000}',
		'\u{feff}',
		'\u{fffd}',
		'\u{fffe}',
		'\u{ffff}',
		'\u{10000}',
		'\u{10ffff}',
	]);
	for c in chars {
		let value = format!("a{c}b");
		let requested = if c == '\n' {
			Style::Literal
		} else {
			Style::Any
		};
		assert_eq!(root(&value, requested), old(&value), "the character {c:?}");
	}
}

#[test]
fn short_strings_are_written_as_the_old_library_writes_them() {
	let pieces = [
		"a", " ", "\n", ":", "#", "-", "?", ",", "[", "'", "\"", "\\", "\t", "\r", "\u{2028}",
		"\u{85}", "é", "\u{feff}", "%", ".",
	];
	let mut strings: Vec<String> = Vec::new();
	for first in pieces {
		strings.push(first.to_string());
		for second in pieces {
			strings.push(format!("{first}{second}"));
			for third in pieces {
				strings.push(format!("{first}{second}{third}"));
			}
		}
	}
	for value in &strings {
		let requested = if value.contains('\n') {
			Style::Literal
		} else {
			Style::Any
		};
		assert_eq!(root(value, requested), old(value), "the input {value:?}");
	}
}

#[test]
fn tags_are_written_as_the_old_library_writes_them() {
	for tag in [
		"x",
		"reset",
		"!",
		"a b",
		"é",
		"a!b",
		"%",
		"a[1],b;c",
		"tag:yaml.org,2002:str",
	] {
		let written_tag = if tag == "!" {
			"!".to_string()
		} else {
			format!("!{tag}")
		};
		let old_tagged = yaml_serde::Value::Tagged(Box::new(yaml_serde::value::TaggedValue {
			tag: yaml_serde::value::Tag::new(tag),
			value: "v".into(),
		}));
		let expected = yaml_serde::to_string(&old_tagged).expect("the old library writes the tag");
		assert_eq!(tagged_root(&written_tag, "v"), expected, "the tag {tag:?}");
	}
}
