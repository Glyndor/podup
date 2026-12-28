//! One clause of a `deny` line, and the two word shapes the other lines share.

use super::{Clause, Form, PathTest};

/// The most values one line may carry.
pub(super) const PER_LINE_VALUES: usize = 32;

/// Whether the word can be a value: 1 to 256 bytes of visible ASCII.
pub(super) fn is_value(word: &str) -> bool {
	(1..=256).contains(&word.len()) && word.bytes().all(|b| b.is_ascii_graphic())
}

/// Whether the word can be a header name or a method (an RFC 9110 token).
pub(crate) fn is_token(word: &str) -> bool {
	is_value(word)
		&& word
			.bytes()
			.all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}

/// Whether the word can name a set: a lower case letter, then up to 31 letters, digits or `-`.
pub(super) fn is_set_name(word: &str) -> bool {
	word.len() <= 32
		&& word.starts_with(|c: char| c.is_ascii_lowercase())
		&& word
			.bytes()
			.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Reads one clause.
pub(super) fn parse(word: &str) -> Result<Clause, &'static str> {
	match word {
		"chunked" => return Ok(Clause::Chunked),
		"repeated-query" => return Ok(Clause::RepeatedQuery),
		"upgrade" => return Ok(Clause::Upgrade),
		_ => {}
	}
	let (key, rest) = word.split_once('=').ok_or("unknown clause")?;
	let test = match key {
		"header" => return header(rest),
		"method" => return methods(rest),
		"form" => return form(rest),
		"path" => PathTest::Path,
		"prefix" => PathTest::Prefix,
		"suffix" => PathTest::Suffix,
		"segment" => PathTest::Segment,
		"segment-prefix" => PathTest::SegmentPrefix,
		"segment-suffix" => PathTest::SegmentSuffix,
		"segment-contains" => PathTest::SegmentContains,
		"last" => PathTest::Last,
		_ => return Err("unknown clause"),
	};
	let from_root = matches!(test, PathTest::Path | PathTest::Prefix);
	let mut values = Vec::new();
	for value in list(rest)? {
		if let Some(name) = value.strip_prefix('@') {
			if !is_set_name(name) {
				return Err("not a valid set name");
			}
		} else if from_root && !value.starts_with('/') {
			return Err("a path value starts with /");
		}
		// A set name keeps its spelling (the set is looked up by it); a value is stored in ASCII lower case, the form the
		// judge compares, so the lowering is paid once at load and not once per request.
		values.push(if value.starts_with('@') {
			value.to_string()
		} else {
			value.to_ascii_lowercase()
		});
	}
	Ok(Clause::Path(test, values))
}

/// A comma list with no empty item.
fn list(text: &str) -> Result<Vec<&str>, &'static str> {
	let items: Vec<&str> = text.split(',').collect();
	if items.iter().any(|item| item.is_empty()) {
		return Err("a clause value is empty");
	}
	if items.len() > PER_LINE_VALUES {
		return Err("too many values on one line");
	}
	if !items.iter().all(|item| is_value(item)) {
		return Err("not a valid value");
	}
	Ok(items)
}

fn header(text: &str) -> Result<Clause, &'static str> {
	let (name, value) = match text.split_once(':') {
		Some((name, value)) => (name, Some(value)),
		None => (text, None),
	};
	if !is_token(name) {
		return Err("not a header name");
	}
	if value == Some("") {
		return Err("a clause value is empty");
	}
	if value.is_some_and(|value| !is_value(value)) {
		return Err("not a valid value");
	}
	Ok(Clause::Header {
		name: name.to_ascii_lowercase(),
		value: value.map(str::to_string),
	})
}

fn methods(text: &str) -> Result<Clause, &'static str> {
	let items = list(text)?;
	if !items.iter().all(|item| is_token(item)) {
		return Err("not a method");
	}
	Ok(Clause::Method(
		items.into_iter().map(str::to_string).collect(),
	))
}

fn form(text: &str) -> Result<Clause, &'static str> {
	let form = match text {
		"double-slash" => Form::DoubleSlash,
		"dot-segment" => Form::DotSegment,
		"encoded-separator" => Form::EncodedSeparator,
		"double-encoding" => Form::DoubleEncoding,
		"encoded-control" => Form::EncodedControl,
		"trailing-dot-space" => Form::TrailingDotSpace,
		"invalid-utf8" => Form::InvalidUtf8,
		_ => return Err("unknown path form"),
	};
	Ok(Clause::Form(form))
}

#[cfg(test)]
#[path = "clause_tests.rs"]
mod tests;
