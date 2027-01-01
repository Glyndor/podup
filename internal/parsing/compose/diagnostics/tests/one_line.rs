use super::super::emit_diagnostic;
use super::*;
use std::sync::{Arc, Mutex};

/// The text the log writes for `msgs`, one warning after another, through the
/// same subscriber the CLI installs.
pub(super) fn logged(msgs: &[String]) -> String {
	let bytes = Arc::new(Mutex::new(Vec::new()));
	let subscriber = crate::ui::log::capture(bytes.clone());
	tracing::subscriber::with_default(subscriber, || {
		for msg in msgs {
			emit_diagnostic(msg);
		}
	});
	let text = bytes.lock().unwrap().clone();
	String::from_utf8(text).unwrap()
}

#[test]
fn an_unknown_key_with_line_breaks_and_controls_is_one_escaped_line() {
	// In double-quoted YAML: LF, CR, NUL, ESC and U+202E written out as escapes
	// or, for the bidi mark, as the character itself.
	let yaml = "\"a\\nb\\rc\\0d\\x1be\u{202e}f\": 1\nservices:\n  web:\n    image: nginx\n";
	let msgs: Vec<String> = diagnostics_for(yaml)
		.into_iter()
		.filter(|m| m.contains("unknown top-level key"))
		.collect();
	assert_eq!(msgs.len(), 1, "got: {msgs:?}");
	let out = logged(&msgs);
	let body = out
		.strip_suffix('\n')
		.unwrap_or_else(|| panic!("no line feed at the end: {out:?}"));
	assert_eq!(out.matches('\n').count(), 1, "more than one line: {out:?}");
	assert!(
		!body.chars().any(char::is_control),
		"raw control character in {out:?}"
	);
	assert!(!body.contains('\u{202e}'), "raw bidi mark in {out:?}");
	assert!(
		body.contains("'a\\nb\\rc\\u{0}d\\u{1b}e\\u{202e}f'"),
		"got: {out:?}"
	);
}

#[test]
fn a_service_name_with_line_breaks_and_controls_is_one_escaped_line() {
	let yaml = "services:\n  \"web\\nx\\x1b\":\n    image: nginx\n    cpu_count: 2\n";
	let msgs: Vec<String> = diagnostics_for(yaml)
		.into_iter()
		.filter(|m| m.contains("cpu_count"))
		.collect();
	assert_eq!(msgs.len(), 1, "got: {msgs:?}");
	let out = logged(&msgs);
	let body = out
		.strip_suffix('\n')
		.unwrap_or_else(|| panic!("no line feed at the end: {out:?}"));
	assert_eq!(out.matches('\n').count(), 1, "more than one line: {out:?}");
	assert!(
		!body.chars().any(char::is_control),
		"raw control character in {out:?}"
	);
	assert!(
		body.contains("service 'web\\nx\\u{1b}': cpu_count"),
		"got: {out:?}"
	);
}

#[test]
fn a_plain_unknown_key_is_logged_as_it_is_today() {
	let msgs: Vec<String> =
		diagnostics_for("servies:\n  x: 1\nservices:\n  web:\n    image: nginx\n")
			.into_iter()
			.filter(|m| m.contains("servies"))
			.collect();
	assert_eq!(msgs.len(), 1, "got: {msgs:?}");
	let out = logged(&msgs);
	assert!(
		out.ends_with(&format!("{}\n", msgs[0])),
		"the line changed: {out:?} for {:?}",
		msgs[0]
	);
	assert_eq!(out.matches('\n').count(), 1, "more than one line: {out:?}");
}
