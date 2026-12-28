use super::parse;

fn map(content: &str) -> std::collections::HashMap<String, String> {
	parse(content).into_iter().collect()
}

#[test]
fn plain_key_value() {
	let m = map("FOO=bar\nBAZ=qux\n");
	assert_eq!(m["FOO"], "bar");
	assert_eq!(m["BAZ"], "qux");
}

#[test]
fn skips_blank_and_comment_lines() {
	let m = map("# header\n\nFOO=bar\n   # indented comment\n");
	assert_eq!(m.len(), 1);
	assert_eq!(m["FOO"], "bar");
}

#[test]
fn strips_double_quotes() {
	assert_eq!(map("FOO=\"bar\"\n")["FOO"], "bar");
}

#[test]
fn strips_single_quotes() {
	assert_eq!(map("FOO='bar'\n")["FOO"], "bar");
}

#[test]
fn double_quoted_keeps_inner_hash() {
	assert_eq!(map("FOO=\"a # b\"\n")["FOO"], "a # b");
}

#[test]
fn single_quoted_is_literal() {
	assert_eq!(map("FOO='a\\nb'\n")["FOO"], "a\\nb");
}

#[test]
fn double_quoted_expands_escapes() {
	assert_eq!(map("FOO=\"a\\nb\\tc\"\n")["FOO"], "a\nb\tc");
}

#[test]
fn unquoted_strips_inline_comment() {
	assert_eq!(map("FOO=bar # trailing\n")["FOO"], "bar");
}

#[test]
fn unquoted_keeps_leading_hash_without_space() {
	assert_eq!(map("FOO=#notacomment\n")["FOO"], "#notacomment");
}

#[test]
fn unquoted_keeps_internal_spaces() {
	assert_eq!(map("FOO=a b c\n")["FOO"], "a b c");
}

#[test]
fn double_quoted_expands_all_escape_kinds() {
	// Measured against `docker compose config` 5.7.0: `\r`, `\\` and `\"`
	// resolve; an escape Docker does not know (`\'`, `\z`) keeps its backslash.
	assert_eq!(map("FOO=\"a\\rb\"\n")["FOO"], "a\rb");
	assert_eq!(map("FOO=\"x\\\\y\"\n")["FOO"], "x\\y");
	assert_eq!(map("FOO=\"q\\\"q\"\n")["FOO"], "q\"q");
	assert_eq!(map("FOO=\"p\\'p\"\n")["FOO"], "p\\'p");
	assert_eq!(map("FOO=\"a\\zb\"\n")["FOO"], "a\\zb");
	// `\a \b \f \v` keep the backslash: decoded they would be control
	// characters, which a value going into the compose file may not hold.
	assert_eq!(map("FOO=\"a\\ab\\fc\"\n")["FOO"], "a\\ab\\fc");
	// `\0` keeps the backslash and loses that one zero, as in Docker.
	assert_eq!(map("FOO=\"a\\0b\"\n")["FOO"], "a\\b");
	assert_eq!(map("FOO=\"a\\077b\"\n")["FOO"], "a\\77b");
}

/// `\$` is a literal dollar. The value is interpolated afterwards, so it comes
/// out of the parser as `$$`, which interpolation reads as one `$` and never as
/// the start of a variable.
#[test]
fn an_escaped_dollar_survives_interpolation_as_a_literal() {
	assert_eq!(map("FOO=\"a\\$HOME\"\n")["FOO"], "a$$HOME");
}

#[test]
fn export_prefix_bare_key_passes_through_host() {
	// `export NAME` with no `=` passes NAME through from the host environment.
	std::env::set_var("PODUP_DOTENV_EXPORT_BARE", "fromhost");
	let m = map("export PODUP_DOTENV_EXPORT_BARE\n");
	assert_eq!(
		m.get("PODUP_DOTENV_EXPORT_BARE").map(String::as_str),
		Some("fromhost")
	);
	std::env::remove_var("PODUP_DOTENV_EXPORT_BARE");
}

#[test]
fn double_quoted_value_spanning_multiple_lines() {
	// A double-quoted value left open on its line continues until the closing
	// quote on a later line; the newline is preserved.
	let m = map("FOO=\"line one\nline two\"\nBAR=after\n");
	assert_eq!(m["FOO"], "line one\nline two");
	assert_eq!(m["BAR"], "after");
}

#[test]
fn export_prefix_stripped() {
	assert_eq!(map("export FOO=bar\n")["FOO"], "bar");
}

#[test]
fn bare_key_passes_through_or_is_omitted() {
	// Present in the host → passed through; absent → omitted (not empty string).
	std::env::set_var("PODUP_DOTENV_BARE_PRESENT", "v");
	std::env::remove_var("PODUP_DOTENV_BARE_ABSENT");
	let m = map("PODUP_DOTENV_BARE_PRESENT\nPODUP_DOTENV_BARE_ABSENT\n");
	assert_eq!(
		m.get("PODUP_DOTENV_BARE_PRESENT").map(String::as_str),
		Some("v")
	);
	assert!(!m.contains_key("PODUP_DOTENV_BARE_ABSENT"));
	std::env::remove_var("PODUP_DOTENV_BARE_PRESENT");
}

#[test]
fn multiline_double_quoted_value() {
	let m = map("FOO=\"line1\nline2\"\nBAR=baz\n");
	assert_eq!(m["FOO"], "line1\nline2");
	assert_eq!(m["BAR"], "baz");
}

#[test]
fn multiline_single_quoted_value() {
	let m = map("FOO='line1\nline2'\n");
	assert_eq!(m["FOO"], "line1\nline2");
}

#[test]
fn strips_leading_utf8_bom() {
	// A file saved as UTF-8-with-BOM must not capture the first key as
	// `\u{feff}FOO`; the BOM is stripped so FOO resolves normally.
	let m = map("\u{feff}FOO=bar\nBAZ=qux\n");
	assert_eq!(m.get("FOO").map(String::as_str), Some("bar"));
	assert_eq!(m.get("BAZ").map(String::as_str), Some("qux"));
	assert!(!m.keys().any(|k| k.starts_with('\u{feff}')));
}

#[test]
fn parse_strict_strips_leading_bom() {
	let pairs = super::parse_strict("\u{feff}FOO=bar\n").unwrap();
	assert_eq!(pairs, vec![("FOO".to_string(), "bar".to_string())]);
}

#[test]
fn parse_strict_errors_on_unterminated_quote() {
	// An unterminated quote would otherwise absorb every following key into
	// one value, silently dropping them. Strict parsing rejects it.
	let err = super::parse_strict("A=\"oops\nB=keep\n").unwrap_err();
	let msg = err.to_string();
	assert!(msg.contains("unterminated"), "got: {msg}");
	assert!(msg.contains('A'), "should name the offending key: {msg}");
}

#[test]
fn parse_strict_ok_on_terminated_multiline() {
	// A properly closed multi-line value still parses in strict mode and the
	// following key survives.
	let pairs = super::parse_strict("FOO=\"line one\nline two\"\nBAR=after\n").unwrap();
	let m: std::collections::HashMap<_, _> = pairs.into_iter().collect();
	assert_eq!(m["FOO"], "line one\nline two");
	assert_eq!(m["BAR"], "after");
}

#[test]
fn lenient_parse_does_not_error_on_unterminated_quote() {
	// The lenient `.env` path never errors: it degrades to consuming the rest
	// of the file (historical behaviour) rather than failing.
	let pairs = parse("A=\"oops\nB=keep\n");
	assert_eq!(pairs.len(), 1);
	assert_eq!(pairs[0].0, "A");
}

#[test]
fn later_duplicate_returned_after_earlier() {
	let pairs = parse("FOO=first\nFOO=second\n");
	assert_eq!(
		pairs,
		vec![
			("FOO".to_string(), "first".to_string()),
			("FOO".to_string(), "second".to_string()),
		]
	);
}

/// `KEY: value` is read as `KEY=value` by the strict reader, instead of being
/// dropped as a bare key.
#[test]
fn strict_reads_a_colon_separated_line_as_an_assignment() {
	let pairs = super::parse_strict("DB_PASSWORD: s3cret\n").unwrap();
	assert_eq!(
		pairs,
		vec![("DB_PASSWORD".to_string(), "s3cret".to_string())]
	);
}

/// In strict mode the colon ends the name of a `KEY: value` line, so the value
/// may hold spaces. A bare line with the same spaces would be an error.
#[test]
fn strict_reads_a_colon_line_whose_value_holds_spaces() {
	let pairs = super::parse_strict("DB_PASSWORD: s3cret value\n").unwrap();
	assert_eq!(
		pairs,
		vec![("DB_PASSWORD".to_string(), "s3cret value".to_string())]
	);
}

/// A `KEY: value` line whose value holds `=` is split at the colon, which comes
/// first: the name is `DATABASE_URL` and the value keeps its `=`.
#[test]
fn strict_splits_a_colon_line_at_the_colon_before_an_equals_in_the_value() {
	let pairs = super::parse_strict("DATABASE_URL: postgres://u:p@h/db?sslmode=require\n").unwrap();
	assert_eq!(
		pairs,
		vec![(
			"DATABASE_URL".to_string(),
			"postgres://u:p@h/db?sslmode=require".to_string()
		)]
	);
}

/// An assignment whose name holds whitespace is an error in the strict reader,
/// as a bare line is.
#[test]
fn strict_rejects_an_assignment_whose_name_has_whitespace() {
	let err = super::parse_strict("DB PASSWORD=s3cret\n").unwrap_err();
	assert!(err.to_string().contains("contains whitespace"), "{err}");
}

/// The raw reader of an `env_file:` entry reads `KEY: value` the same way, with
/// the value kept as written.
#[test]
fn raw_reads_a_colon_separated_line_as_an_assignment() {
	let pairs = super::parse_raw("DB_PASSWORD: s3cret\n").unwrap();
	assert_eq!(
		pairs,
		vec![("DB_PASSWORD".to_string(), "s3cret".to_string())]
	);
}

/// A line with a space in its name and no separator is an error in the strict
/// reader, not a line that sets nothing.
#[test]
fn strict_rejects_a_bare_line_whose_name_has_whitespace() {
	let err = super::parse_strict("DB_PASSWORD s3cret\n").unwrap_err();
	assert!(err.to_string().contains("contains whitespace"), "{err}");
}

#[test]
fn raw_rejects_a_bare_line_whose_name_has_whitespace() {
	assert!(super::parse_raw("DB_PASSWORD s3cret\n").is_err());
}

#[test]
fn strict_rejects_a_colon_line_whose_name_has_whitespace() {
	let err = super::parse_strict("DB PASSWORD: s3cret\n").unwrap_err();
	assert!(err.to_string().contains("contains whitespace"), "{err}");
}

/// The lenient reader of the default `.env` still drops such lines, as it did
/// before the strict readers changed.
#[test]
fn lenient_parse_still_drops_a_bare_line_whose_name_has_whitespace() {
	assert!(parse("DB_PASSWORD s3cret\n").is_empty());
}

#[test]
fn lenient_parse_still_drops_a_colon_line() {
	assert!(parse("DB_PASSWORD: s3cret\n").is_empty());
}

/// A bare key the host sets still passes through in the strict reader.
#[test]
fn strict_bare_key_still_passes_through_from_the_host() {
	std::env::set_var("PODUP_DOTENV_STRICT_BARE", "fromhost");
	let pairs = super::parse_strict("PODUP_DOTENV_STRICT_BARE\n").unwrap();
	std::env::remove_var("PODUP_DOTENV_STRICT_BARE");
	assert_eq!(
		pairs,
		vec![(
			"PODUP_DOTENV_STRICT_BARE".to_string(),
			"fromhost".to_string()
		)]
	);
}

/// The raw reader splits a `KEY: value` line at the colon when the value holds
/// `=`, so the name is `DATABASE_URL` and the value keeps its `=`.
#[test]
fn raw_splits_a_colon_line_at_the_colon_before_an_equals_in_the_value() {
	let pairs = super::parse_raw("DATABASE_URL: postgres://u:p@h/db?sslmode=require\n").unwrap();
	assert_eq!(
		pairs,
		vec![(
			"DATABASE_URL".to_string(),
			"postgres://u:p@h/db?sslmode=require".to_string()
		)]
	);
}

/// A name ends at its first colon in both readers, so `A:B=c` is `A` = `B=c` in each.
#[test]
fn raw_and_strict_read_a_colon_inside_a_name_the_same_way() {
	let expected = vec![("A".to_string(), "B=c".to_string())];
	assert_eq!(super::parse_raw("A:B=c\n").unwrap(), expected);
	assert_eq!(super::parse_strict("A:B=c\n").unwrap(), expected);
}

/// A `: value` line has no name, so the strict reader refuses it instead of
/// dropping it.
#[test]
fn strict_refuses_a_colon_line_with_no_name() {
	let err = super::parse_strict(": s3cret\n").unwrap_err();
	assert!(err.to_string().contains("no variable name"), "{err}");
}

#[test]
fn raw_refuses_a_colon_line_whose_name_has_whitespace() {
	let err = super::parse_raw("DB PASSWORD: s3cret\n").unwrap_err();
	assert!(err.to_string().contains("contains whitespace"), "{err}");
}

#[test]
fn raw_refuses_a_colon_line_with_no_name() {
	let err = super::parse_raw(": s3cret\n").unwrap_err();
	assert!(err.to_string().contains("no variable name"), "{err}");
}

/// A strict line that has no name before its `=` is refused, not skipped.
#[test]
fn a_strict_line_with_no_name_is_an_error() {
	let err = super::parse_strict("=value\n").expect_err("a line with no name is refused");
	assert!(
		matches!(err, crate::error::ComposeError::EnvFile(_)),
		"{err:?}"
	);
	assert!(err.to_string().contains("no variable name"), "{err}");
}

/// In the strict reader a colon ends the name as an `=` does: `FOO:BAR` is the
/// assignment of `BAR` to `FOO`.
#[test]
fn a_strict_colon_line_is_an_assignment() {
	assert_eq!(
		super::parse_strict("FOO:BAR\n").unwrap(),
		vec![("FOO".to_string(), "BAR".to_string())]
	);
}

/// The raw reader writes the value as it stands, a leading blank included.
#[test]
fn the_raw_value_keeps_its_leading_blank() {
	assert_eq!(
		super::parse_raw("KEY= value\n").unwrap(),
		vec![("KEY".to_string(), " value".to_string())]
	);
}

/// A `:` ends a name only in the strict reader. After the quoted `A`, the line
/// `epp{A:-${B}}\` has no `=` for the lenient reader, which drops it, while the
/// strict reader reads the name `epp{A` and the value `-${B}}\`.
#[test]
fn a_colon_ends_a_name_only_in_the_strict_reader() {
	let text = "A=\"\\n\\t\\u{11000u{110000}\\x\\\\\"\nepporx\\\\\"\nepp{A:-${B}}\\\n  more\n";
	let lenient = parse(text);
	let strict = super::parse_strict(text).unwrap();
	assert_eq!(lenient.len(), 1, "{lenient:?}");
	assert_eq!(lenient[0].0, "A");
	assert_eq!(strict.len(), 2, "{strict:?}");
	assert_eq!(strict[0], lenient[0]);
	assert_eq!(strict[1], ("epp{A".to_string(), "-${B}}\\".to_string()));
}
