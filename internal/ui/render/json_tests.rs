use super::*;

/// The text of `escaped` decodes to `original`, the value that was rendered.
fn reads_back(escaped: &str, original: &serde_json::Value) {
	let back: serde_json::Value = serde_json::from_str(escaped).unwrap();
	assert_eq!(&back, original, "{escaped}");
}

#[test]
fn a_tag_character_above_the_bmp_is_a_surrogate_pair() {
	let original = serde_json::json!({"v": "\u{e0041}"});
	let text = serde_json::to_string(&original).unwrap();
	let escaped = escape_json(&text);
	assert_eq!(escaped, r#"{"v":"\udb40\udc41"}"#);
	reads_back(&escaped, &original);
}

#[test]
fn the_first_tag_character_is_a_surrogate_pair_too() {
	let original = serde_json::json!({"v": "\u{e0001}"});
	let text = serde_json::to_string(&original).unwrap();
	let escaped = escape_json(&text);
	assert_eq!(escaped, r#"{"v":"\udb40\udc01"}"#);
	reads_back(&escaped, &original);
}

#[test]
fn c1_controls_are_written_as_four_digit_escapes() {
	for (c, escape) in [('\u{9b}', r"\u009b"), ('\u{85}', r"\u0085")] {
		let original = serde_json::json!({"v": format!("x{c}y")});
		let text = serde_json::to_string(&original).unwrap();
		let escaped = escape_json(&text);
		assert!(escaped.contains(escape), "{escaped}");
		assert!(!escaped.contains(c), "{escaped}");
		reads_back(&escaped, &original);
	}
}

#[test]
fn del_is_written_as_a_four_digit_escape() {
	let original = serde_json::json!({"v": "a\u{7f}b"});
	let text = serde_json::to_string(&original).unwrap();
	let escaped = escape_json(&text);
	assert_eq!(escaped, r#"{"v":"a\u007fb"}"#);
	reads_back(&escaped, &original);
}

#[test]
fn bidirectional_and_zero_width_characters_are_escaped() {
	for (c, escape) in [
		('\u{202e}', r"\u202e"),
		('\u{200b}', r"\u200b"),
		('\u{2028}', r"\u2028"),
		('\u{2029}', r"\u2029"),
		('\u{feff}', r"\ufeff"),
	] {
		let original = serde_json::json!({"v": format!("x{c}y")});
		let text = serde_json::to_string(&original).unwrap();
		let escaped = escape_json(&text);
		assert!(escaped.contains(escape), "{escaped}");
		assert!(!escaped.contains(c), "{escaped}");
		reads_back(&escaped, &original);
	}
}

#[test]
fn a_pretty_document_keeps_its_line_feeds_and_spaces() {
	let original = serde_json::json!({"a": "x\u{202e}y", "b": [1, 2], "c": {"d": "e"}});
	let pretty = serde_json::to_string_pretty(&original).unwrap();
	let escaped = escape_json(&pretty);
	assert_eq!(escaped, pretty.replace('\u{202e}', r"\u202e"));
	assert!(escaped.contains("\n  \"a\": \"x\\u202ey\",\n"), "{escaped}");
	assert_eq!(escaped.lines().count(), pretty.lines().count());
	reads_back(&escaped, &original);
}

#[test]
fn a_key_with_such_a_character_is_escaped_and_reads_back() {
	let original = serde_json::json!({"k\u{202e}\u{e0041}": "v"});
	let text = serde_json::to_string(&original).unwrap();
	let escaped = escape_json(&text);
	assert_eq!(escaped, r#"{"k\u202e\udb40\udc41":"v"}"#);
	reads_back(&escaped, &original);
}

#[test]
fn accents_checkmarks_and_emoji_are_left_as_they_are() {
	let text = "{\"a\": \"é✓\u{1f600}\"}";
	let escaped = escape_json(text);
	assert!(matches!(escaped, Cow::Borrowed(_)));
	assert_eq!(escaped, text);
}

#[test]
fn a_document_without_such_characters_is_borrowed() {
	let text = "{\n  \"a\": \"tab\\tline\\n\"\n}";
	assert!(matches!(escape_json(text), Cow::Borrowed(_)));
}

#[test]
fn every_character_the_terminal_would_act_on_is_ascii_and_reads_back() {
	for code in 0..=0x10_ffff_u32 {
		let Some(c) = char::from_u32(code) else {
			continue;
		};
		if !(is_terminal_unsafe(c) || ('\u{7f}'..='\u{9f}').contains(&c)) {
			continue;
		}
		let original = serde_json::Value::String(format!("a{c}b"));
		let text = serde_json::to_string(&original).unwrap();
		let escaped = escape_json(&text);
		assert!(escaped.is_ascii(), "U+{code:04X}: {escaped}");
		assert_eq!(
			serde_json::from_str::<serde_json::Value>(&escaped).unwrap(),
			original,
			"U+{code:04X}"
		);
	}
}

#[test]
fn del_c1_and_a_bidi_key_in_a_pretty_document_decode_to_the_same_value() {
	let original = serde_json::json!({"k\u{7f}": "x\u{9b}2J\u{85}y", "plain": "ok é"});
	let rendered = serde_json::to_string_pretty(&original).unwrap();
	assert!(rendered.contains('\u{9b}'), "serde_json leaves C1 raw");
	let escaped = escape_json(&rendered);
	assert!(!escaped.chars().any(|c| ('\u{7f}'..='\u{9f}').contains(&c)));
	reads_back(&escaped, &original);
	let original = serde_json::json!({"k\u{202e}": "x\u{200b}y\u{2066}", "plain": "ok \u{e9}"});
	let rendered = serde_json::to_string_pretty(&original).unwrap();
	let escaped = escape_json(&rendered);
	assert!(!escaped
		.chars()
		.any(|c| matches!(c, '\u{202e}' | '\u{200b}' | '\u{2066}')));
	assert!(escaped.contains("\\u202e"));
	reads_back(&escaped, &original);
}
