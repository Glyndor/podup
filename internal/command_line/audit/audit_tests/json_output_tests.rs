//! The `--format json` document of the audit: the serde text of the report
//! plus one newline, and the characters a terminal acts on come out as escapes
//! that read back to the same values.

use super::*;

use crate::audit::Severity;

/// The document `render_json_to` must write for `report`: the same value it
/// builds, printed by serde and followed by the newline `writeln!` adds.
fn expected_text(report: &AuditReport) -> String {
	let findings: Vec<serde_json::Value> = report
		.findings
		.iter()
		.map(|f| {
			serde_json::json!({
				"check": f.check,
				"reason": f.reason,
				"service": f.service,
				"severity": f.severity.as_str(),
			})
		})
		.collect();
	format!("{}\n", serde_json::json!({ "findings": findings }))
}

/// Render `report` through the sink the tests read, as text.
fn render_text(report: &AuditReport) -> String {
	let mut buf: Vec<u8> = Vec::new();
	render_json_to(&mut buf, report).expect("render");
	String::from_utf8(buf).expect("the document is UTF-8")
}

#[test]
fn empty_report_is_the_serde_text_plus_one_newline() {
	let report = AuditReport::default();
	let text = render_text(&report);
	assert_eq!(text, "{\"findings\":[]}\n");
	assert_eq!(text, expected_text(&report));
}

#[test]
fn ordinary_finding_is_the_serde_text_plus_one_newline() {
	let report = AuditReport {
		findings: vec![Finding {
			service: "web".into(),
			check: "writable_root",
			reason: "the root filesystem is writable".into(),
			severity: Severity::Medium,
		}],
	};
	let text = render_text(&report);
	assert_eq!(text, expected_text(&report));
	assert!(!text.contains("\\u"), "ordinary text was escaped: {text}");
}

#[test]
fn quotes_backslashes_and_bidi_override_in_a_finding_read_back_exactly() {
	let service = "web\"x";
	let reason = "say \"hi\" \\ and \u{202e}";
	let report = AuditReport {
		findings: vec![Finding {
			service: service.into(),
			check: "writable_root",
			reason: reason.into(),
			severity: Severity::Medium,
		}],
	};
	let text = render_text(&report);
	assert!(
		!text.contains('\u{202e}'),
		"raw U+202E in the document: {text:?}"
	);
	assert!(text.contains("\\u202e"), "no escape for U+202E: {text:?}");
	let parsed: serde_json::Value = serde_json::from_str(&text).expect("JSON parses");
	assert_eq!(parsed["findings"][0]["service"], service);
	assert_eq!(parsed["findings"][0]["reason"], reason);
}
