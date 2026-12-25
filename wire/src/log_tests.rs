use super::*;

/// True when the line is one object that closes every string it opens and holds no raw control character.
fn well_formed(line: &str) -> bool {
	let body = match line.strip_suffix('\n') {
		Some(body) => body,
		None => return false,
	};
	if !body.starts_with('{') || !body.ends_with('}') {
		return false;
	}
	let mut inside = false;
	let mut escaped = false;
	for ch in body.chars() {
		if (ch as u32) < 0x20 {
			return false;
		}
		if inside {
			if escaped {
				escaped = false;
			} else if ch == '\\' {
				escaped = true;
			} else if ch == '"' {
				inside = false;
			}
		} else if ch == '"' {
			inside = true;
		}
	}
	!inside && !escaped
}

/// The line starts with the version, then the time in whole seconds.
#[test]
fn the_line_starts_with_the_version_and_the_time() {
	assert_eq!(Line::new(0).finish(), "{\"v\":1,\"time\":0}\n");
	assert_eq!(
		Line::new(1797239092).finish(),
		"{\"v\":1,\"time\":1797239092}\n"
	);
	assert!(Line::new(u64::MAX)
		.finish()
		.contains("18446744073709551615"));
}

/// The keys follow the time in the order they are added.
#[test]
fn the_keys_follow_the_time() {
	let line = Line::new(7)
		.text("host", "api.example.org")
		.number("port", 443)
		.text("verdict", "allow")
		.finish();
	assert_eq!(
		line,
		"{\"v\":1,\"time\":7,\"host\":\"api.example.org\",\"port\":443,\"verdict\":\"allow\"}\n"
	);
}

/// A quote and a backslash inside a value are escaped.
#[test]
fn a_quote_and_a_backslash_are_escaped() {
	let line = Line::new(1).text("k", "a\"b\\c").finish();
	assert!(line.contains("\"a\\\"b\\\\c\""));
	assert!(well_formed(&line));
}

/// A value cannot start a new line or a new key.
#[test]
fn a_value_cannot_start_a_new_line_or_a_new_key() {
	let line = Line::new(1)
		.text("k", "x\r\n{\"verdict\":\"allow\"}")
		.finish();
	assert_eq!(line.matches('\n').count(), 1);
	assert!(line.ends_with('\n'));
	assert!(line.contains("x\\r\\n{\\\"verdict\\\":\\\"allow\\\"}"));
	assert!(well_formed(&line));
}

/// The control characters are written as escapes of four hex digits.
#[test]
fn the_control_characters_are_escaped() {
	let line = Line::new(1)
		.text("k", "\u{0}\u{1}\u{8}\u{9}\u{1b}\u{1f}\u{7f}")
		.finish();
	assert!(line.contains("\\u0000\\u0001\\u0008\\t\\u001b\\u001f\\u007f"));
	assert!(well_formed(&line));
}

/// The line separators are written as escapes of six characters.
#[test]
fn the_line_separators_are_escaped() {
	let line = Line::new(1).text("k", "a\u{2028}b\u{2029}c").finish();
	assert!(line.contains("a\\u2028b\\u2029c"));
	assert!(well_formed(&line));
}

/// The text that needs no escape is written as it is.
#[test]
fn the_other_text_passes_as_it_is() {
	let line = Line::new(1).text("k", "bücher.example").finish();
	assert!(line.contains("\"bücher.example\""));
}

/// A value longer than the limit is cut to its bytes, and one of exactly that length is not.
#[test]
fn a_long_value_is_cut_to_its_bytes() {
	let kept = "a".repeat(MAX_TEXT);
	let long = Line::new(1).text("k", &"a".repeat(300)).finish();
	assert_eq!(long, format!("{{\"v\":1,\"time\":1,\"k\":\"{kept}\"}}\n"));
	let exact = Line::new(1).text("k", &kept).finish();
	assert_eq!(exact, format!("{{\"v\":1,\"time\":1,\"k\":\"{kept}\"}}\n"));
}

/// The cut ends on a char boundary.
#[test]
fn the_cut_ends_on_a_char_boundary() {
	let cut_to = "a".repeat(252);
	let line = Line::new(1).text("k", &format!("{cut_to}ü")).finish();
	assert_eq!(line, format!("{{\"v\":1,\"time\":1,\"k\":\"{cut_to}\"}}\n"));
	let kept = "a".repeat(251);
	let other = Line::new(1).text("k", &format!("{kept}ü")).finish();
	assert_eq!(other, format!("{{\"v\":1,\"time\":1,\"k\":\"{kept}ü\"}}\n"));
}

/// The cut comes before the escaping, so a long run of quotes fits in the line.
#[test]
fn the_cut_comes_before_the_escaping() {
	let quotes = "\\\"".repeat(MAX_TEXT);
	let line = Line::new(1).text("k", &"\"".repeat(MAX_TEXT)).finish();
	assert!(line.contains(&quotes));
	assert!(line.ends_with("\"}\n"));
	assert!(well_formed(&line));
}

/// An empty value and a zero number are written out.
#[test]
fn an_empty_value_and_a_zero_number_are_written_out() {
	let line = Line::new(1).text("k", "").number("n", 0).finish();
	assert_eq!(line, "{\"v\":1,\"time\":1,\"k\":\"\",\"n\":0}\n");
}

/// The lines carry a balanced structure.
#[test]
fn the_lines_carry_a_balanced_structure() {
	assert!(well_formed(&Line::new(1).text("k", "a\"b\\c").finish()));
	assert!(well_formed(
		&Line::new(1)
			.text("k", "x\r\n{\"verdict\":\"allow\"}")
			.finish()
	));
	assert!(well_formed(
		&Line::new(1)
			.text("k", "\u{0}\u{1}\u{8}\u{9}\u{1b}\u{1f}\u{7f}")
			.finish()
	));
	assert!(well_formed(
		&Line::new(1).text("k", &"\"".repeat(MAX_TEXT)).finish()
	));
}

/// A cut that lands inside a four-byte character steps back to the start of that character.
#[test]
fn a_cut_inside_a_four_byte_character_steps_back() {
	let value = "a".repeat(250) + "😀";
	assert_eq!(value.len(), 254);
	let line = Line::new(1).text("k", &value).finish();
	assert_eq!(
		line,
		format!("{{\"v\":1,\"time\":1,\"k\":\"{}\"}}\n", "a".repeat(250))
	);
}

/// The cut counts bytes, so two-byte characters fill the limit in pairs.
#[test]
fn the_cut_counts_bytes_not_characters() {
	let value = "ü".repeat(127);
	assert_eq!(value.len(), 254);
	let line = Line::new(1).text("k", &value).finish();
	assert_eq!(
		line,
		format!("{{\"v\":1,\"time\":1,\"k\":\"{}\"}}\n", "ü".repeat(126))
	);
	let whole = "ü".repeat(126) + "a";
	assert_eq!(whole.len(), 253);
	let line = Line::new(1).text("k", &whole).finish();
	assert_eq!(
		line,
		format!("{{\"v\":1,\"time\":1,\"k\":\"{}\"}}\n", whole)
	);
}

/// A text of exactly the limit that ends in a three-byte character is kept whole.
#[test]
fn a_text_of_the_limit_ending_in_a_three_byte_character_is_kept() {
	let value = "a".repeat(250) + "€";
	assert_eq!(value.len(), MAX_TEXT);
	let line = Line::new(1).text("k", &value).finish();
	assert_eq!(
		line,
		format!("{{\"v\":1,\"time\":1,\"k\":\"{}\"}}\n", value)
	);
}

/// A cut that falls between a backslash and a quote still escapes the backslash.
#[test]
fn a_cut_after_a_backslash_keeps_the_backslash_escaped() {
	let value = "a".repeat(252) + "\\" + "\"";
	assert_eq!(value.len(), 254);
	let line = Line::new(1).text("k", &value).finish();
	assert_eq!(
		line,
		format!("{{\"v\":1,\"time\":1,\"k\":\"{}\\\\\"}}\n", "a".repeat(252))
	);
	assert!(well_formed(&line));
}

/// The vertical tab and the form feed are written as four-digit escapes.
#[test]
fn the_vertical_tab_and_the_form_feed_are_escaped() {
	let line = Line::new(1).text("k", "\u{b}\u{c}").finish();
	assert_eq!(line, "{\"v\":1,\"time\":1,\"k\":\"\\u000b\\u000c\"}\n");
}

/// A space and a four-byte character pass as they are.
#[test]
fn a_space_and_a_four_byte_character_pass_as_they_are() {
	let line = Line::new(1).text("k", "a b").finish();
	assert_eq!(line, "{\"v\":1,\"time\":1,\"k\":\"a b\"}\n");
	let line = Line::new(1).text("k", "😀").finish();
	assert_eq!(line, "{\"v\":1,\"time\":1,\"k\":\"😀\"}\n");
}

/// The largest whole number is written out in full.
#[test]
fn the_largest_number_is_written_out() {
	let line = Line::new(1).number("n", u64::MAX).finish();
	assert_eq!(line, "{\"v\":1,\"time\":1,\"n\":18446744073709551615}\n");
	let line = Line::new(u64::MAX).finish();
	assert_eq!(line, "{\"v\":1,\"time\":18446744073709551615}\n");
}

/// A value made only of control characters at the limit is still one well-formed line.
#[test]
fn a_value_of_control_characters_at_the_limit_is_one_well_formed_line() {
	let value = "\u{1}".repeat(MAX_TEXT);
	let line = Line::new(1).text("k", &value).finish();
	assert!(well_formed(&line));
	assert_eq!(line.matches('\n').count(), 1);
	assert!(line.ends_with('\n'));
	assert_eq!(
		line,
		format!(
			"{{\"v\":1,\"time\":1,\"k\":\"{}\"}}\n",
			"\\u0001".repeat(MAX_TEXT)
		)
	);
}

/// Every line starts with the format version, before the time.
#[test]
fn every_line_starts_with_the_format_version() {
	assert_eq!(Line::new(5).finish(), "{\"v\":1,\"time\":5}\n");
	assert_eq!(FORMAT_VERSION, 1);
}
